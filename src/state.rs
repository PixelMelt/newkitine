use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use soulseek::client::Client;
use sqlx::MySqlPool;

use super::behavior::Behavior;
use super::geo::Geo;
use super::lidarr::Lidarr;
use super::profile::Profile;
use super::projection::Projection;
use super::pushover::Notifier;
use super::settings::SettingsState;
use super::stats::StatsSink;
use super::transfers::TransferTotals;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

pub struct App {
    pub client: Client,
    pub profile: Arc<Profile>,
    pub transfer_totals: Arc<TransferTotals>,
    pub db: MySqlPool,
    pub projection: Projection,
    pub settings: SettingsState,
    pub geo: Option<Geo>,
    pub stats: StatsSink,
    pub behavior: Behavior,
    pub pushover: Notifier,
    pub lidarr: Lidarr,
    pub list_mutation: tokio::sync::Mutex<()>,
}
