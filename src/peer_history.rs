use sqlx::{MySql, MySqlPool, QueryBuilder, Row};

use super::stats::PeerActivity;

pub(super) async fn record_activity(
    pool: &MySqlPool,
    batch: &[(String, PeerActivity)],
) -> Result<(), sqlx::Error> {
    QueryBuilder::<MySql>::new(
        "INSERT INTO users_seen
            (username, first_seen, last_seen, searches, searches_matched, queue_requests,
             queue_rejected, browses, info_requests, folder_requests, connections, last_ip, country) ",
    )
    .push_values(batch, |mut row, (username, activity)| {
        row.push_bind(username)
            .push_bind(activity.first_seen)
            .push_bind(activity.last_seen)
            .push_bind(activity.searches)
            .push_bind(activity.searches_matched)
            .push_bind(activity.queue_requests)
            .push_bind(activity.queue_rejected)
            .push_bind(activity.browses)
            .push_bind(activity.info_requests)
            .push_bind(activity.folder_requests)
            .push_bind(activity.connections)
            .push_bind(&activity.last_ip)
            .push_bind(&activity.country);
    })
    .push(
        " ON DUPLICATE KEY UPDATE
            last_seen = GREATEST(last_seen, VALUES(last_seen)),
            searches = searches + VALUES(searches),
            searches_matched = searches_matched + VALUES(searches_matched),
            queue_requests = queue_requests + VALUES(queue_requests),
            queue_rejected = queue_rejected + VALUES(queue_rejected),
            browses = browses + VALUES(browses),
            info_requests = info_requests + VALUES(info_requests),
            folder_requests = folder_requests + VALUES(folder_requests),
            connections = connections + VALUES(connections),
            last_ip = COALESCE(VALUES(last_ip), last_ip),
            country = COALESCE(VALUES(country), country)",
    )
    .build()
    .persistent(false)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn record_user_shares(
    pool: &MySqlPool,
    username: &str,
    files: u32,
    folders: u32,
    timestamp: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO users_seen (username, first_seen, last_seen, shared_files, shared_folders, stats_seen_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON DUPLICATE KEY UPDATE
            last_seen = GREATEST(last_seen, VALUES(last_seen)),
            shared_files = VALUES(shared_files),
            shared_folders = VALUES(shared_folders),
            stats_seen_at = VALUES(stats_seen_at)",
    )
    .bind(username)
    .bind(timestamp)
    .bind(timestamp)
    .bind(files)
    .bind(folders)
    .bind(timestamp)
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn last_ip(pool: &MySqlPool, username: &str) -> Option<String> {
    sqlx::query("SELECT last_ip FROM users_seen WHERE username = ?")
        .bind(username)
        .fetch_optional(pool)
        .await
        .expect("last ip lookup")
        .and_then(|row| row.get(0))
}
