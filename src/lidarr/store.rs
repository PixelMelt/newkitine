use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use soulseek::storage::{
    Download, DownloadRequest, DownloadStore, OpenedDownload, download_folder,
};
use soulseek::types::BoxFuture;

type FileKey = (String, String);

#[derive(Clone, Default)]
pub(super) struct Routes(Arc<Mutex<HashMap<FileKey, PathBuf>>>);

impl Routes {
    pub fn open(&self, username: &str, virtual_path: &str, folder: &Path) {
        self.0.lock().unwrap().insert(
            (username.to_owned(), virtual_path.to_owned()),
            folder.to_owned(),
        );
    }

    pub fn close(&self, username: &str, virtual_path: &str) {
        self.0
            .lock()
            .unwrap()
            .remove(&(username.to_owned(), virtual_path.to_owned()));
    }

    fn folder(&self, request: &DownloadRequest<'_>) -> Option<PathBuf> {
        let key = (request.username.to_owned(), request.virtual_path.to_owned());
        self.0.lock().unwrap().get(&key).cloned()
    }
}

pub(super) struct GrabDownloads {
    pub routes: Routes,
    pub inner: Arc<dyn DownloadStore>,
}

impl DownloadStore for GrabDownloads {
    fn destination(&self, request: &DownloadRequest<'_>) -> String {
        match self.routes.folder(request) {
            Some(mut folder) => {
                folder.extend(download_folder(request, false));
                folder.display().to_string()
            }
            None => self.inner.destination(request),
        }
    }

    fn existing(&self, downloads: Vec<Download>) -> BoxFuture<Vec<io::Result<Option<String>>>> {
        self.inner.existing(downloads)
    }

    fn open(&self, download: Download, restart: bool) -> BoxFuture<io::Result<OpenedDownload>> {
        self.inner.open(download, restart)
    }

    fn finish(&self, download: Download) -> BoxFuture<io::Result<String>> {
        self.inner.finish(download)
    }

    fn discard(&self, download: Download) -> BoxFuture<io::Result<()>> {
        self.inner.discard(download)
    }
}

#[cfg(test)]
mod tests {
    use soulseek::storage::LocalDownloads;

    use super::*;

    #[test]
    fn only_a_routed_file_leaves_the_download_folder() {
        let routes = Routes::default();
        let store = GrabDownloads {
            routes: routes.clone(),
            inner: Arc::new(
                LocalDownloads::new("/data".into(), "/data/incomplete".into(), true).unwrap(),
            ),
        };
        let request = DownloadRequest {
            username: "peer",
            virtual_path: "Music\\Album\\CD1\\01.flac",
            root: Some("Music\\Album"),
        };
        assert_eq!(store.destination(&request), "/data/peer/Album/CD1");
        routes.open("peer", request.virtual_path, Path::new("/data/lidarr/1"));
        assert_eq!(store.destination(&request), "/data/lidarr/1/Album/CD1");
        routes.close("peer", request.virtual_path);
        assert_eq!(store.destination(&request), "/data/peer/Album/CD1");
    }
}
