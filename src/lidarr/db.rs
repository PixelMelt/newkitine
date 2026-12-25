use sqlx::{MySqlPool, Row};

use super::grabs::{Grab, GrabState};

fn columns(state: &GrabState) -> (&'static str, Option<&str>, Option<i64>) {
    match state {
        GrabState::Active => ("active", None, None),
        GrabState::Completed { at } => ("completed", None, Some(*at)),
        GrabState::Failed { at, reason } => ("failed", Some(reason), Some(*at)),
    }
}

pub(super) async fn load(pool: &MySqlPool) -> Vec<Grab> {
    sqlx::query(
        "SELECT id, title, category, username, folder, files, state, failure, added_at, ended_at
         FROM lidarr_grabs ORDER BY added_at",
    )
    .fetch_all(pool)
    .await
    .expect("load lidarr grabs")
    .into_iter()
    .map(|row| {
        let id: String = row.get(0);
        let files = serde_json::from_str(&row.get::<String, _>(5))
            .unwrap_or_else(|error| panic!("corrupt files for lidarr grab {id}: {error}"));
        let state = match (row.get::<String, _>(6).as_str(), row.get(7), row.get(9)) {
            ("active", None, None) => GrabState::Active,
            ("completed", None, Some(at)) => GrabState::Completed { at },
            ("failed", Some(reason), Some(at)) => GrabState::Failed { at, reason },
            (state, ..) => panic!("corrupt state {state} for lidarr grab {id}"),
        };
        Grab {
            id,
            title: row.get(1),
            category: row.get(2),
            username: row.get(3),
            folder: row.get(4),
            files,
            state,
            added_at: row.get(8),
            progress: Default::default(),
        }
    })
    .collect()
}

pub(super) async fn insert(pool: &MySqlPool, grab: &Grab) -> Result<(), sqlx::Error> {
    let (state, failure, ended_at) = columns(&grab.state);
    sqlx::query(
        "INSERT INTO lidarr_grabs
            (id, title, category, username, folder, files, state, failure, added_at, ended_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&grab.id)
    .bind(&grab.title)
    .bind(&grab.category)
    .bind(&grab.username)
    .bind(&grab.folder)
    .bind(serde_json::to_string(&grab.files).unwrap())
    .bind(state)
    .bind(failure)
    .bind(grab.added_at)
    .bind(ended_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub(super) async fn update(
    executor: impl sqlx::MySqlExecutor<'_>,
    grab: &Grab,
) -> Result<(), sqlx::Error> {
    let (state, failure, ended_at) = columns(&grab.state);
    sqlx::query(
        "UPDATE lidarr_grabs SET files = ?, state = ?, failure = ?, ended_at = ? WHERE id = ?",
    )
    .bind(serde_json::to_string(&grab.files).unwrap())
    .bind(state)
    .bind(failure)
    .bind(ended_at)
    .bind(&grab.id)
    .execute(executor)
    .await?;
    Ok(())
}

pub(super) async fn delete(pool: &MySqlPool, id: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM lidarr_grabs WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}
