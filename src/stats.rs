use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use soulseek::client::Observation;
use sqlx::MySqlPool;
use sqlx::Row;

use super::api;
use super::db;
use super::geo::Geo;
use super::peer_history::record_activity;
use super::state::App;

const FLUSH_INTERVAL: Duration = Duration::from_secs(900);
const FLUSH_ROWS: usize = 1000;

#[derive(Default)]
pub struct StatsSink {
    pending: Mutex<HashMap<String, PeerActivity>>,
    writing: tokio::sync::Mutex<()>,
}

#[derive(Default)]
pub struct PeerActivity {
    pub first_seen: i64,
    pub last_seen: i64,
    pub searches: u32,
    pub searches_matched: u32,
    pub queue_requests: u32,
    pub queue_rejected: u32,
    pub browses: u32,
    pub info_requests: u32,
    pub folder_requests: u32,
    pub connections: u32,
    pub last_ip: Option<String>,
    pub country: Option<String>,
}

impl PeerActivity {
    fn locate(&mut self, ip: Ipv4Addr, geo: Option<&Geo>) {
        self.last_ip = Some(ip.to_string());
        if let Some(geo) = geo {
            self.country = geo.country(ip);
        }
    }
}

impl StatsSink {
    fn update(&self, username: &str, timestamp: i64, apply: impl FnOnce(&mut PeerActivity)) {
        let mut pending = self.pending.lock().unwrap();
        let entry = pending
            .entry(username.to_owned())
            .or_insert_with(|| PeerActivity {
                first_seen: timestamp,
                ..Default::default()
            });
        entry.last_seen = timestamp;
        apply(entry);
    }

    pub fn record(&self, observation: &Observation, geo: Option<&Geo>, timestamp: i64) {
        let (Observation::SearchSeen { username, .. }
        | Observation::QueueRequest { username, .. }
        | Observation::BrowseRequest { username }
        | Observation::UserInfoRequest { username }
        | Observation::FolderContentsRequest { username }
        | Observation::PeerConnected { username, .. }) = observation;
        self.update(username, timestamp, |entry| match observation {
            Observation::SearchSeen { matched, .. } => {
                entry.searches += 1;
                entry.searches_matched += u32::from(*matched);
            }
            Observation::QueueRequest { accepted, .. } => {
                entry.queue_requests += 1;
                entry.queue_rejected += u32::from(!accepted);
            }
            Observation::BrowseRequest { .. } => entry.browses += 1,
            Observation::UserInfoRequest { .. } => entry.info_requests += 1,
            Observation::FolderContentsRequest { .. } => entry.folder_requests += 1,
            Observation::PeerConnected { ip, .. } => {
                entry.connections += 1;
                if let Some(ip) = ip {
                    entry.locate(*ip, geo);
                }
            }
        });
    }

    pub fn record_address(&self, username: &str, ip: Ipv4Addr, geo: Option<&Geo>, timestamp: i64) {
        self.update(username, timestamp, |entry| entry.locate(ip, geo));
    }

    pub fn forget_searches(&self, username: &str) {
        if let Some(entry) = self.pending.lock().unwrap().get_mut(username) {
            entry.searches = 0;
            entry.searches_matched = 0;
        }
    }

    fn drain(&self) -> Vec<(String, PeerActivity)> {
        let mut drained: Vec<_> = std::mem::take(&mut *self.pending.lock().unwrap())
            .into_iter()
            .collect();
        drained.sort_by_cached_key(|(username, _)| username.to_lowercase());
        drained
    }

    pub async fn flush(&self, pool: &MySqlPool) {
        let _writing = self.writing.lock().await;
        for batch in self.drain().chunks(FLUSH_ROWS) {
            record_activity(pool, batch)
                .await
                .unwrap_or_else(|error| db::fatal(error));
        }
    }
}

pub async fn flush_loop(app: Arc<App>) {
    let mut interval = tokio::time::interval(FLUSH_INTERVAL);
    loop {
        interval.tick().await;
        app.stats.flush(&app.db).await;
    }
}

async fn transfer_stats(app: &App, utc_offset: i64) -> serde_json::Value {
    let snapshot = app.transfer_totals.snapshot();
    let mut totals = serde_json::Map::new();
    totals.insert(
        "download".into(),
        serde_json::json!({
            "count": snapshot.downloads.count,
            "bytes": snapshot.downloads.bytes,
            "avg_speed_bps": snapshot.downloads.avg_speed_bps,
        }),
    );
    totals.insert(
        "upload".into(),
        serde_json::json!({
            "count": snapshot.uploads.count,
            "bytes": snapshot.uploads.bytes,
            "avg_speed_bps": snapshot.uploads.avg_speed_bps,
        }),
    );
    let pool = &app.db;

    let mut weekday_uploads = [0i64; 7];
    for row in sqlx::query(
        "SELECT CAST(MOD(FLOOR((CAST(finished_at AS SIGNED) + ?) / 86400) + 3, 7) AS UNSIGNED) AS d,
                COUNT(*)
         FROM transfer_history WHERE direction = 'upload' GROUP BY d",
    )
    .bind(utc_offset)
    .fetch_all(pool)
    .await
    .expect("weekday uploads")
    {
        weekday_uploads[row.get::<u64, _>(0) as usize] = row.get(1);
    }

    serde_json::json!({
        "totals": totals,
        "unique_upload_users": snapshot.upload_users,
        "top_files": top_uploads(pool, "virtual_path").await,
        "top_users": top_uploads(pool, "username").await,
        "weekday_uploads": weekday_uploads,
    })
}

async fn top_uploads(pool: &MySqlPool, column: &str) -> Vec<serde_json::Value> {
    sqlx::query(&format!(
        "SELECT {column}, COUNT(*) AS c, CAST(SUM(COALESCE(bytes, size)) AS UNSIGNED)
         FROM transfer_history WHERE direction = 'upload'
         GROUP BY {column} ORDER BY c DESC LIMIT 10"
    ))
    .fetch_all(pool)
    .await
    .expect("top uploads")
    .into_iter()
    .map(|row| {
        serde_json::json!({
            column: row.get::<String, _>(0),
            "count": row.get::<i64, _>(1),
            "bytes": row.get::<u64, _>(2),
        })
    })
    .collect()
}

async fn peers_seen(pool: &MySqlPool, limit: u32) -> serde_json::Value {
    let total: i64 = sqlx::query("SELECT COUNT(*) FROM users_seen")
        .fetch_one(pool)
        .await
        .expect("peers total")
        .get(0);

    let countries: Vec<serde_json::Value> = sqlx::query(
        "SELECT country, COUNT(*) AS c FROM users_seen
         WHERE country IS NOT NULL GROUP BY country ORDER BY c DESC",
    )
    .fetch_all(pool)
    .await
    .expect("peer countries")
    .into_iter()
    .map(|row| {
        serde_json::json!({
            "country": row.get::<String, _>(0),
            "count": row.get::<i64, _>(1),
        })
    })
    .collect();

    let users: Vec<serde_json::Value> = sqlx::query(
        "SELECT username, first_seen, last_seen, searches, searches_matched, queue_requests,
                queue_rejected, browses, info_requests, folder_requests, connections, last_ip,
                country, shared_files, shared_folders, verdict, restriction
         FROM users_seen ORDER BY last_seen DESC LIMIT ?",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .expect("peers seen")
    .into_iter()
    .map(|row| {
        serde_json::json!({
            "username": row.get::<String, _>(0),
            "first_seen": row.get::<i64, _>(1),
            "last_seen": row.get::<i64, _>(2),
            "searches": row.get::<u32, _>(3),
            "searches_matched": row.get::<u32, _>(4),
            "queue_requests": row.get::<u32, _>(5),
            "queue_rejected": row.get::<u32, _>(6),
            "browses": row.get::<u32, _>(7),
            "info_requests": row.get::<u32, _>(8),
            "folder_requests": row.get::<u32, _>(9),
            "connections": row.get::<u32, _>(10),
            "last_ip": row.get::<Option<String>, _>(11),
            "country": row.get::<Option<String>, _>(12),
            "shared_files": row.get::<Option<u32>, _>(13),
            "shared_folders": row.get::<Option<u32>, _>(14),
            "verdict": row.get::<String, _>(15),
            "restriction": row.get::<String, _>(16),
        })
    })
    .collect();

    serde_json::json!({ "total": total, "countries": countries, "users": users })
}

async fn verdict_users(pool: &MySqlPool) -> serde_json::Value {
    let users: Vec<serde_json::Value> = sqlx::query(
        "SELECT username, verdict, COALESCE(evidence, ''), restriction, last_ip, country,
                shared_files, shared_folders, last_seen, convicted_at
         FROM users_seen WHERE verdict IN ('abusive', 'leech') ORDER BY last_seen DESC",
    )
    .fetch_all(pool)
    .await
    .expect("verdict users")
    .into_iter()
    .map(|row| {
        serde_json::json!({
            "username": row.get::<String, _>(0),
            "verdict": row.get::<String, _>(1),
            "evidence": row.get::<String, _>(2),
            "restriction": row.get::<String, _>(3),
            "last_ip": row.get::<Option<String>, _>(4),
            "country": row.get::<Option<String>, _>(5),
            "shared_files": row.get::<Option<u32>, _>(6),
            "shared_folders": row.get::<Option<u32>, _>(7),
            "last_seen": row.get::<i64, _>(8),
            "convicted_at": row.get::<Option<i64>, _>(9),
        })
    })
    .collect();
    serde_json::json!({ "users": users })
}

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/stats/transfers", get(stats_transfers))
        .route("/api/stats/peers", get(stats_peers))
        .route("/api/stats/verdicts", get(stats_verdicts))
}

#[derive(Deserialize)]
struct TransfersQuery {
    #[serde(default)]
    utc_offset: i64,
}

const UTC_OFFSET_MAX: i64 = 14 * 3600;

async fn stats_transfers(
    State(app): State<Arc<App>>,
    Query(query): Query<TransfersQuery>,
) -> axum::response::Response {
    if !(-UTC_OFFSET_MAX..=UTC_OFFSET_MAX).contains(&query.utc_offset) {
        return axum::http::StatusCode::BAD_REQUEST.into_response();
    }
    Json(transfer_stats(&app, query.utc_offset).await).into_response()
}

#[derive(Deserialize)]
struct PeersQuery {
    #[serde(default = "default_peers_limit")]
    limit: u32,
}

fn default_peers_limit() -> u32 {
    100
}

const PEERS_LIMIT_MAX: u32 = 1000;

async fn stats_peers(
    State(app): State<Arc<App>>,
    Query(query): Query<PeersQuery>,
) -> axum::response::Response {
    if query.limit > PEERS_LIMIT_MAX {
        return api::limit_rejected(query.limit, PEERS_LIMIT_MAX);
    }
    app.stats.flush(&app.db).await;
    Json(peers_seen(&app.db, query.limit).await).into_response()
}

async fn stats_verdicts(State(app): State<Arc<App>>) -> Json<serde_json::Value> {
    Json(verdict_users(&app.db).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(username: &str, matched: bool) -> Observation {
        Observation::SearchSeen {
            username: username.into(),
            query: "query".into(),
            matched,
        }
    }

    #[test]
    fn activity_adds_up_per_peer_until_it_is_drained() {
        let sink = StatsSink::default();
        sink.record(&search("zoe", true), None, 100);
        sink.record(&search("Bob", false), None, 110);
        sink.record(&search("zoe", false), None, 120);
        sink.record_address("zoe", Ipv4Addr::new(1, 2, 3, 4), None, 130);

        let drained = sink.drain();

        let names: Vec<&str> = drained.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Bob", "zoe"]);
        let zoe = &drained[1].1;
        assert_eq!((zoe.first_seen, zoe.last_seen), (100, 130));
        assert_eq!((zoe.searches, zoe.searches_matched), (2, 1));
        assert_eq!(zoe.last_ip.as_deref(), Some("1.2.3.4"));
        assert!(sink.drain().is_empty());
    }

    #[test]
    fn forgetting_searches_keeps_the_other_counters() {
        let sink = StatsSink::default();
        sink.record(&search("bob", true), None, 100);
        sink.record(
            &Observation::BrowseRequest {
                username: "bob".into(),
            },
            None,
            100,
        );

        sink.forget_searches("bob");
        sink.forget_searches("nobody");

        let drained = sink.drain();
        assert_eq!(drained.len(), 1);
        let bob = &drained[0].1;
        assert_eq!((bob.searches, bob.searches_matched, bob.browses), (0, 0, 1));
    }
}
