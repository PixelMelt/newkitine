use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use soulseek::client::{AbortResult, EnqueueResult};
use soulseek::storage::Download;
use soulseek::types::{TransferDirection, TransferSnapshot, TransferStatus};
use tracing::{debug, info, warn};

use crate::db::fatal;
use crate::state::{App, now};

use super::db;
use super::release::Offer;

const GRAB_FOLDER: &str = "lidarr";
const SWEEP_INTERVAL: Duration = Duration::from_secs(30);
const ENQUEUE_GRACE_SECS: i64 = 60;
const FAILED_SWEEP_LIMIT: u64 = 10 * 60 / SWEEP_INTERVAL.as_secs();
const IDLE_SWEEP_LIMIT: u64 = 6 * 60 * 60 / SWEEP_INTERVAL.as_secs();

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct GrabFile {
    pub virtual_path: String,
    pub size: u64,
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GrabState {
    Active,
    Completed { at: i64 },
    Failed { at: i64, reason: String },
}

#[derive(Debug, Default)]
pub(super) struct Progress {
    lowest_remaining: Option<u64>,
    idle_sweeps: u64,
    failed_sweeps: u64,
}

#[derive(Debug)]
pub(super) struct Grab {
    pub id: String,
    pub title: String,
    pub category: String,
    pub username: String,
    pub folder: String,
    pub files: Vec<GrabFile>,
    pub state: GrabState,
    pub added_at: i64,
    pub progress: Progress,
}

impl Grab {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }

    pub fn owns(&self, transfer: &TransferSnapshot) -> bool {
        transfer.direction == TransferDirection::Download
            && transfer.username == self.username
            && transfer
                .destination
                .as_deref()
                .is_some_and(|destination| Path::new(destination).starts_with(&self.folder))
    }

    pub fn remaining(&self, transfers: &[&TransferSnapshot]) -> u64 {
        let received: u64 = transfers
            .iter()
            .filter(|transfer| self.owns(transfer))
            .filter(|transfer| transfer.status != TransferStatus::Finished)
            .map(|transfer| transfer.bytes_done.min(transfer.size))
            .sum();
        let unfinished: u64 = self
            .files
            .iter()
            .filter(|file| !file.finished)
            .map(|file| file.size)
            .sum();
        unfinished.saturating_sub(received)
    }

    fn file_finished(&mut self, virtual_path: &str, now: i64) {
        for file in &mut self.files {
            file.finished |= file.virtual_path == virtual_path;
        }
        if self.state == GrabState::Active && self.files.iter().all(|file| file.finished) {
            self.state = GrabState::Completed { at: now };
        }
    }

    fn failure(&mut self, transfers: &[&TransferSnapshot], now: i64) -> Option<String> {
        let remaining = self.remaining(transfers);
        if self
            .progress
            .lowest_remaining
            .is_none_or(|lowest| remaining < lowest)
        {
            self.progress.lowest_remaining = Some(remaining);
            self.progress.idle_sweeps = 0;
            self.progress.failed_sweeps = 0;
        }
        let mut waiting = false;
        let mut failed = None;
        for file in self.files.iter().filter(|file| !file.finished) {
            let transfer = transfers
                .iter()
                .find(|transfer| transfer.virtual_path == file.virtual_path && self.owns(transfer));
            match transfer.map(|transfer| (transfer.status, &transfer.failure_reason)) {
                None if now - self.added_at < ENQUEUE_GRACE_SECS => waiting = true,
                None => return Some(format!("{} left the download list", file.virtual_path)),
                Some((TransferStatus::Aborted, _)) => {
                    return Some(format!("{} was aborted", file.virtual_path));
                }
                Some((TransferStatus::Failed, reason)) => failed = reason.clone(),
                Some(_) => waiting = true,
            }
        }
        self.progress.idle_sweeps += 1;
        if failed.is_some() && !waiting {
            self.progress.failed_sweeps += 1;
        }
        if self.progress.failed_sweeps > FAILED_SWEEP_LIMIT {
            return failed;
        }
        (self.progress.idle_sweeps > IDLE_SWEEP_LIMIT)
            .then(|| "the uploader sent nothing for too long".into())
    }
}

pub(super) fn download_folder(app: &App) -> Result<PathBuf, String> {
    Ok(app.settings.local_download_dir()?.join(GRAB_FOLDER))
}

pub(super) async fn start(app: Arc<App>, offer: Offer, category: String) -> Result<String, String> {
    let added_at = now();
    let id = format!("newkitine_{}_{added_at}", offer.id);
    let folder = download_folder(&app)?.join(&id);
    let grab = Grab {
        id: id.clone(),
        title: offer.title,
        category,
        username: offer.username.clone(),
        folder: folder.display().to_string(),
        files: offer
            .files
            .iter()
            .map(|file| GrabFile {
                virtual_path: file.name.clone(),
                size: file.size,
                finished: false,
            })
            .collect(),
        state: GrabState::Active,
        added_at,
        progress: Progress::default(),
    };
    info!(id, title = grab.title, "starting a grab for lidarr");
    let mut grabs = app.lidarr.grabs.lock().await;
    db::insert(&app.db, &grab)
        .await
        .map_err(|error| format!("cannot store the grab: {error}"))?;
    let grab = grabs.push_mut(grab);
    let routes = &app.lidarr.routes;
    for file in offer.files {
        routes.open(&offer.username, &file.name, &folder);
        let result = app
            .client
            .download(
                &offer.username,
                &file.name,
                file.size,
                file.attributes,
                Some(&offer.root),
            )
            .await;
        routes.close(&offer.username, &file.name);
        let reason = match result {
            EnqueueResult::Enqueued => continue,
            EnqueueResult::AlreadyActive => format!("{} is already downloading", file.name),
            EnqueueResult::PathTooLong => "a file path is too long".into(),
        };
        fail(&app, grab, reason).await;
        break;
    }
    Ok(id)
}

async fn fail(app: &App, grab: &mut Grab, reason: String) {
    warn!(
        id = grab.id,
        title = grab.title,
        reason,
        "lidarr grab failed"
    );
    grab.state = GrabState::Failed { at: now(), reason };
    db::update(&app.db, grab)
        .await
        .unwrap_or_else(|error| fatal(error));
}

pub async fn file_finished(
    app: &App,
    executor: impl sqlx::MySqlExecutor<'_>,
    transfer: &TransferSnapshot,
) -> Result<(), sqlx::Error> {
    let mut grabs = app.lidarr.grabs.lock().await;
    let Some(grab) = grabs.iter_mut().find(|grab| grab.owns(transfer)) else {
        return Ok(());
    };
    grab.file_finished(&transfer.virtual_path, now());
    db::update(executor, grab).await
}

pub async fn sweep_loop(app: Arc<App>) {
    let mut ticks = tokio::time::interval(SWEEP_INTERVAL);
    loop {
        ticks.tick().await;
        sweep(&app).await;
    }
}

async fn sweep(app: &App) {
    let mut grabs = app.lidarr.grabs.lock().await;
    let now = now();
    let mut failures = Vec::new();
    {
        let data = app.projection.read();
        if !data.session.logged_in {
            return;
        }
        let transfers = data.transfers.downloads();
        for (index, grab) in grabs.iter_mut().enumerate() {
            if grab.state == GrabState::Active
                && let Some(reason) = grab.failure(&transfers, now)
            {
                failures.push((index, reason));
            }
        }
    }
    for (index, reason) in failures {
        fail(app, &mut grabs[index], reason).await;
    }
    for grab in grabs.iter() {
        if matches!(grab.state, GrabState::Failed { .. }) {
            abort(app, grab).await;
        }
    }
}

async fn abort(app: &App, grab: &Grab) -> Vec<TransferSnapshot> {
    let unfinished: Vec<TransferSnapshot> = app
        .projection
        .read()
        .transfers
        .downloads()
        .into_iter()
        .filter(|transfer| transfer.status != TransferStatus::Finished && grab.owns(transfer))
        .cloned()
        .collect();
    for transfer in &unfinished {
        if transfer.status == TransferStatus::Aborted {
            continue;
        }
        let result = app
            .client
            .abort_transfer(TransferDirection::Download, transfer.id)
            .await;
        if result == AbortResult::NotFound {
            debug!(id = transfer.id.0, "a grabbed transfer is already gone");
        }
    }
    unfinished
}

pub(super) async fn remove(app: Arc<App>, id: String, delete_files: bool) -> Result<(), String> {
    let mut grabs = app.lidarr.grabs.lock().await;
    let Some(index) = grabs.iter().position(|grab| grab.id == id) else {
        return Ok(());
    };
    let unfinished = abort(&app, &grabs[index]).await;
    if delete_files {
        let store = app.settings.download_store(&app.settings.effective())?;
        for transfer in unfinished {
            let path = transfer.virtual_path.clone();
            store
                .discard(Download {
                    username: transfer.username,
                    virtual_path: transfer.virtual_path,
                    size: transfer.size,
                    destination: grabs[index].folder.clone(),
                })
                .await
                .map_err(|error| format!("cannot discard the partial of {path}: {error}"))?;
        }
        let folder = grabs[index].folder.clone();
        tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&folder) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(format!("cannot delete {folder}: {error}"))
            }
            _ => Ok(()),
        })
        .await
        .expect("folder removal panicked")?;
    }
    db::delete(&app.db, &id)
        .await
        .map_err(|error| format!("cannot delete the grab: {error}"))?;
    grabs.remove(index);
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use soulseek::types::{FileAttributes, TransferId};

    use super::*;

    const START: i64 = 1_000_000;

    pub fn grab(paths: &[&str]) -> Grab {
        Grab {
            id: "newkitine_1".into(),
            title: "Artist - Album [FLAC]".into(),
            category: "music".into(),
            username: "peer".into(),
            folder: "/data/lidarr/newkitine_1".into(),
            files: paths
                .iter()
                .map(|path| GrabFile {
                    virtual_path: path.to_string(),
                    size: 100,
                    finished: false,
                })
                .collect(),
            state: GrabState::Active,
            added_at: START,
            progress: Progress::default(),
        }
    }

    pub fn transfer(path: &str, status: TransferStatus, bytes_done: u64) -> TransferSnapshot {
        TransferSnapshot {
            id: TransferId(1),
            direction: TransferDirection::Download,
            username: "peer".into(),
            virtual_path: path.into(),
            destination: Some("/data/lidarr/newkitine_1/Album".into()),
            size: 100,
            bytes_done,
            status,
            failure_reason: (status == TransferStatus::Failed).then(|| "Banned".into()),
            file_path: None,
            queue_place: 0,
            speed_bps: 0,
            attributes: FileAttributes::default(),
        }
    }

    #[test]
    fn a_grab_owns_only_downloads_inside_its_folder() {
        let grab = grab(&["a"]);
        let owned = transfer("a", TransferStatus::Queued, 0);
        assert!(grab.owns(&owned));
        for other in [
            TransferSnapshot {
                destination: Some("/data/lidarr/newkitine_10/Album".into()),
                ..owned.clone()
            },
            TransferSnapshot {
                direction: TransferDirection::Upload,
                ..owned.clone()
            },
            TransferSnapshot {
                username: "other".into(),
                ..owned.clone()
            },
        ] {
            assert!(!grab.owns(&other));
        }
    }

    #[test]
    fn a_grab_completes_once_every_file_finished() {
        let mut grab = grab(&["a", "b"]);
        grab.file_finished("a", START);
        grab.file_finished("a", START);
        assert_eq!(grab.state, GrabState::Active);
        grab.file_finished("b", START + 5);
        assert_eq!(grab.state, GrabState::Completed { at: START + 5 });
    }

    #[test]
    fn a_failed_grab_stays_failed_when_a_late_file_lands() {
        let mut grab = grab(&["a"]);
        let failed = GrabState::Failed {
            at: START,
            reason: "aborted".into(),
        };
        grab.state = failed.clone();
        grab.file_finished("a", START + 1);
        assert_eq!(grab.state, failed);
    }

    #[test]
    fn remaining_bytes_count_partial_files_once() {
        let mut grab = grab(&["a", "b", "c"]);
        grab.file_finished("a", START);
        let finished = transfer("a", TransferStatus::Finished, 100);
        let partial = transfer("b", TransferStatus::Transferring, 30);
        assert_eq!(grab.remaining(&[&finished, &partial]), 170);
        assert_eq!(grab.remaining(&[&partial]), 170);
    }

    #[test]
    fn a_missing_transfer_fails_the_grab_after_the_enqueue_grace() {
        let mut grab = grab(&["a"]);
        assert_eq!(grab.failure(&[], START + 1), None);
        let reason = grab.failure(&[], START + ENQUEUE_GRACE_SECS).unwrap();
        assert!(reason.contains("left the download list"));
    }

    #[test]
    fn an_aborted_file_fails_the_grab_at_once() {
        let mut grab = grab(&["a", "b"]);
        let (a, b) = (
            transfer("a", TransferStatus::Transferring, 10),
            transfer("b", TransferStatus::Aborted, 0),
        );
        assert!(grab.failure(&[&a, &b], START).unwrap().contains("aborted"));
    }

    fn sweeps(grab: &mut Grab, transfers: &[&TransferSnapshot], count: u64) -> Option<String> {
        (0..count).find_map(|_| grab.failure(transfers, START))
    }

    #[test]
    fn failed_files_fail_the_grab_only_when_nothing_else_moves() {
        let mut grab = grab(&["a", "b"]);
        let failed = transfer("a", TransferStatus::Failed, 0);
        let retried = transfer("a", TransferStatus::Queued, 0);
        let moving = transfer("b", TransferStatus::Transferring, 10);
        let other = transfer("b", TransferStatus::Failed, 10);
        let limit = FAILED_SWEEP_LIMIT;
        assert_eq!(sweeps(&mut grab, &[&failed, &moving], 2 * limit), None);
        assert_eq!(sweeps(&mut grab, &[&failed, &other], limit), None);
        assert_eq!(sweeps(&mut grab, &[&retried, &other], limit), None);
        let restarted = transfer("b", TransferStatus::Queued, 0);
        assert_eq!(sweeps(&mut grab, &[&failed, &restarted], 1), None);
        assert_eq!(
            sweeps(&mut grab, &[&failed, &other], 1),
            Some("Banned".into())
        );
    }

    #[test]
    fn a_grab_without_progress_fails_after_the_idle_limit() {
        let mut grab = grab(&["a"]);
        let queued = transfer("a", TransferStatus::Queued, 0);
        let moved = transfer("a", TransferStatus::Transferring, 1);
        assert_eq!(sweeps(&mut grab, &[&queued], IDLE_SWEEP_LIMIT), None);
        assert_eq!(sweeps(&mut grab, &[&moved], IDLE_SWEEP_LIMIT), None);
        assert!(sweeps(&mut grab, &[&moved], 1).is_some());
    }
}
