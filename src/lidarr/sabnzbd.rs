use std::sync::Arc;

use axum::extract::{Multipart, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use quick_xml::events::Event;
use serde::Deserialize;
use serde_json::{Value, json};
use soulseek::types::{TransferSnapshot, TransferStatus};

use crate::api;
use crate::state::App;

use super::grabs::{self, Grab, GrabState};

const VERSION: &str = "4.3.0";
const CATEGORIES: &[&str] = &["*", "music"];
const MEBIBYTE: f64 = 1024.0 * 1024.0;

pub(super) fn router() -> Router<Arc<App>> {
    Router::new().route("/api/sabnzbd/api", get(command).post(upload))
}

#[derive(Deserialize)]
struct SabnzbdQuery {
    mode: String,
    name: Option<String>,
    value: Option<String>,
    #[serde(default)]
    del_files: u8,
    cat: Option<String>,
}

async fn command(State(app): State<Arc<App>>, Query(query): Query<SabnzbdQuery>) -> Json<Value> {
    Json(run(app, query).await.unwrap_or_else(refusal))
}

fn refusal(error: String) -> Value {
    json!({ "status": false, "error": error })
}

async fn run(app: Arc<App>, query: SabnzbdQuery) -> Result<Value, String> {
    match (query.mode.as_str(), query.name.as_deref()) {
        ("version", None) => Ok(json!({ "version": VERSION })),
        ("get_config", None) => {
            let complete_dir = app.settings.local_download_dir()?;
            Ok(json!({ "config": {
                "misc": { "complete_dir": complete_dir },
                "categories": CATEGORIES
                    .iter()
                    .map(|name| json!({ "name": name, "dir": "" }))
                    .collect::<Vec<_>>(),
            } }))
        }
        ("queue", None) => {
            let grabs = app.lidarr.grabs.lock().await;
            let data = app.projection.read();
            let transfers = data.transfers.downloads();
            let slots: Vec<Value> = grabs
                .iter()
                .filter(|grab| grab.state == GrabState::Active)
                .enumerate()
                .map(|(index, grab)| queue_slot(index, grab, &transfers))
                .collect();
            Ok(json!({ "queue": { "paused": false, "slots": slots } }))
        }
        ("history", None) => {
            let grabs = app.lidarr.grabs.lock().await;
            let slots: Vec<Value> = grabs.iter().rev().filter_map(history_slot).collect();
            Ok(json!({ "history": { "slots": slots } }))
        }
        ("queue" | "history", Some("delete")) => {
            let id = query.value.ok_or("value names no download")?;
            let removal = grabs::remove(app, id, query.del_files == 1);
            tokio::spawn(removal)
                .await
                .expect("grab removal panicked")?;
            Ok(json!({ "status": true }))
        }
        (mode, name) => Err(format!("not implemented: mode {mode}, name {name:?}")),
    }
}

async fn upload(
    State(app): State<Arc<App>>,
    Query(query): Query<SabnzbdQuery>,
    form: Multipart,
) -> Json<Value> {
    Json(add_file(app, query, form).await.unwrap_or_else(refusal))
}

async fn add_file(
    app: Arc<App>,
    query: SabnzbdQuery,
    mut form: Multipart,
) -> Result<Value, String> {
    if query.mode != "addfile" {
        return Err(format!("not implemented: posting mode {}", query.mode));
    }
    api::require_login(&app).map_err(|_| "newkitine is not connected to Soulseek")?;
    let unreadable = |error| format!("cannot read the upload: {error}");
    while let Some(field) = form.next_field().await.map_err(unreadable)? {
        if field.name() != Some("name") {
            continue;
        }
        let id = offer_id(&field.text().await.map_err(unreadable)?)?;
        let offer = app
            .lidarr
            .offer(&id)
            .ok_or("this release is no longer known, search again")?;
        let category = query.cat.unwrap_or_else(|| "*".into());
        let grab = tokio::spawn(grabs::start(app, offer, category))
            .await
            .expect("grab panicked")?;
        return Ok(json!({ "status": true, "nzo_ids": [grab] }));
    }
    Err("the upload has no NZB".into())
}

fn offer_id(nzb: &str) -> Result<String, String> {
    let mut reader = quick_xml::Reader::from_str(nzb);
    loop {
        match reader
            .read_event()
            .map_err(|error| format!("cannot parse the NZB: {error}"))?
        {
            Event::Start(element) if element.name().as_ref() == "segment" => {
                let text = reader
                    .read_text(element.name())
                    .map_err(|error| format!("cannot parse the NZB: {error}"))?;
                return Ok(text.trim().to_owned());
            }
            Event::Eof => return Err("the NZB names no segment".into()),
            _ => {}
        }
    }
}

fn queue_slot(index: usize, grab: &Grab, transfers: &[&TransferSnapshot]) -> Value {
    let (size, remaining) = (grab.size(), grab.remaining(transfers));
    let moving: Vec<&&TransferSnapshot> = transfers
        .iter()
        .filter(|transfer| transfer.status == TransferStatus::Transferring && grab.owns(transfer))
        .collect();
    let speed: u64 = moving
        .iter()
        .map(|transfer| u64::from(transfer.speed_bps))
        .sum();
    let seconds = remaining.checked_div(speed).unwrap_or(0);
    json!({
        "index": index,
        "nzo_id": grab.id,
        "filename": grab.title,
        "cat": grab.category,
        "status": if moving.is_empty() { "Queued" } else { "Downloading" },
        "priority": "Normal",
        "mb": format!("{:.2}", size as f64 / MEBIBYTE),
        "mbleft": format!("{:.2}", remaining as f64 / MEBIBYTE),
        "percentage": format!("{:.0}", 100.0 - 100.0 * remaining as f64 / size as f64),
        "timeleft": format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60),
    })
}

fn history_slot(grab: &Grab) -> Option<Value> {
    let (status, fail_message, ended_at) = match &grab.state {
        GrabState::Active => return None,
        GrabState::Completed { at } => ("Completed", "", at),
        GrabState::Failed { at, reason } => ("Failed", reason.as_str(), at),
    };
    Some(json!({
        "nzo_id": grab.id,
        "name": grab.title,
        "nzb_name": format!("{}.nzb", grab.title),
        "category": grab.category,
        "status": status,
        "fail_message": fail_message,
        "bytes": grab.size(),
        "download_time": ended_at - grab.added_at,
        "storage": grab.folder,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::grabs::tests::{grab, transfer};
    use super::super::indexer::tests::{document, offer};
    use super::*;

    #[test]
    fn an_nzb_leads_back_to_its_offer() {
        let offer = offer();
        assert_eq!(offer_id(&document(&offer)).unwrap(), offer.id);
        assert!(offer_id("<nzb></nzb>").is_err());
        assert!(offer_id("not an nzb").is_err());
    }

    #[test]
    fn an_active_grab_is_queued_until_a_file_moves() {
        let grab = grab(&["a", "b"]);
        let queued = transfer("a", TransferStatus::Queued, 0);
        let slot = queue_slot(0, &grab, &[&queued]);
        assert_eq!(slot["status"], "Queued");
        assert_eq!(
            (&slot["percentage"], &slot["timeleft"]),
            (&json!("0"), &json!("0:00:00"))
        );

        let moving = TransferSnapshot {
            speed_bps: 1,
            ..transfer("a", TransferStatus::Transferring, 100)
        };
        let slot = queue_slot(0, &grab, &[&moving]);
        assert_eq!(slot["status"], "Downloading");
        assert_eq!(
            (&slot["percentage"], &slot["timeleft"]),
            (&json!("50"), &json!("0:01:40"))
        );
    }

    #[test]
    fn only_ended_grabs_are_history() {
        let mut grab = grab(&["a"]);
        assert!(history_slot(&grab).is_none());
        let at = grab.added_at + 60;
        grab.state = GrabState::Completed { at };
        let slot = history_slot(&grab).unwrap();
        assert_eq!(slot["status"], "Completed");
        assert_eq!(slot["storage"], grab.folder.as_str());
        assert_eq!(slot["download_time"], 60);
        grab.state = GrabState::Failed {
            at,
            reason: "Banned".into(),
        };
        let slot = history_slot(&grab).unwrap();
        assert_eq!(
            (&slot["status"], &slot["fail_message"]),
            (&json!("Failed"), &json!("Banned"))
        );
    }
}
