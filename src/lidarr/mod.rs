mod db;
mod grabs;
mod indexer;
mod naming;
mod quality;
mod release;
mod sabnzbd;
mod store;

pub use grabs::{file_finished, sweep_loop};

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use axum::Router;
use soulseek::storage::DownloadStore;
use sqlx::MySqlPool;

use grabs::Grab;
use release::Offer;
use store::{GrabDownloads, Routes};

use super::state::App;

const MAX_REMEMBERED_OFFERS: usize = 2000;

pub struct Lidarr {
    offers: Mutex<VecDeque<Offer>>,
    searching: Arc<tokio::sync::Mutex<()>>,
    grabs: tokio::sync::Mutex<Vec<Grab>>,
    routes: Routes,
}

impl Lidarr {
    pub async fn load(pool: &MySqlPool) -> Self {
        Self::new(db::load(pool).await)
    }

    fn new(grabs: Vec<Grab>) -> Self {
        Self {
            offers: Mutex::default(),
            searching: Arc::default(),
            grabs: tokio::sync::Mutex::new(grabs),
            routes: Routes::default(),
        }
    }

    pub fn route_downloads(&self, inner: Arc<dyn DownloadStore>) -> Arc<dyn DownloadStore> {
        Arc::new(GrabDownloads {
            routes: self.routes.clone(),
            inner,
        })
    }

    fn remember(&self, found: &[Offer]) {
        let mut offers = self.offers.lock().unwrap();
        offers.retain(|known| found.iter().all(|offer| offer.id != known.id));
        offers.extend(found.iter().cloned());
        let excess = offers.len().saturating_sub(MAX_REMEMBERED_OFFERS);
        offers.drain(..excess);
    }

    fn offer(&self, id: &str) -> Option<Offer> {
        let offers = self.offers.lock().unwrap();
        offers.iter().find(|offer| offer.id == id).cloned()
    }
}

pub(super) fn router() -> Router<Arc<App>> {
    indexer::router().merge(sabnzbd::router())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(id: usize, title: &str) -> Offer {
        Offer {
            id: id.to_string(),
            title: title.into(),
            username: "peer".into(),
            root: "Music".into(),
            files: Vec::new(),
            size: 0,
            lossless: true,
        }
    }

    #[test]
    fn remembered_offers_are_replaced_by_id_and_bounded() {
        let lidarr = Lidarr::new(Vec::new());
        lidarr.remember(&[offer(0, "old"), offer(1, "kept")]);
        lidarr.remember(&[offer(0, "new")]);
        assert_eq!(lidarr.offer("0").unwrap().title, "new");
        assert_eq!(lidarr.offers.lock().unwrap().len(), 2);

        let more: Vec<Offer> = (2..=MAX_REMEMBERED_OFFERS)
            .map(|id| offer(id, "more"))
            .collect();
        lidarr.remember(&more);
        assert!(lidarr.offer("1").is_none());
        assert!(lidarr.offer("0").is_some());
    }
}
