use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use soulseek::types::{USERNAME_LIMIT, UserData, UserStats, UserStatus};
use sqlx::MySqlPool;
use sqlx::Row;

use super::api;
use super::behavior;
use super::contract::AppEvent;
use super::db;
use super::projection::ProjectionWriter;
use super::state::{App, now};
use super::users::status_string;

#[derive(Clone, serde::Serialize)]
pub struct ChatMessage {
    pub id: u64,
    pub sender: String,
    pub message: String,
    pub timestamp: i64,
}

#[derive(Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Private,
    Room,
}

impl ConversationKind {
    fn as_str(self) -> &'static str {
        match self {
            ConversationKind::Private => "private",
            ConversationKind::Room => "room",
        }
    }
}

#[derive(Default, serde::Serialize)]
pub struct RoomsView {
    pub available: Vec<RoomEntry>,
    pub joined: HashMap<String, RoomView>,
}

#[derive(Clone, serde::Serialize)]
pub struct RoomEntry {
    pub name: String,
    pub users: u32,
}

#[derive(Default, Clone, serde::Serialize)]
pub struct RoomView {
    pub users: Vec<RoomUserView>,
}

#[derive(Clone, serde::Serialize)]
pub struct RoomUserView {
    pub username: String,
    pub status: String,
    pub stats: UserStats,
    pub country: Option<String>,
}

fn room_user_view(user: UserData) -> RoomUserView {
    RoomUserView {
        username: user.username,
        status: status_string(UserStatus::from_u32(user.status)).into(),
        stats: user.stats,
        country: user.country,
    }
}

#[derive(Default)]
pub struct Chat {
    partners: Vec<String>,
    rooms: RoomsView,
}

impl Chat {
    pub fn load(partners: Vec<String>) -> Self {
        Self {
            partners,
            ..Default::default()
        }
    }

    pub fn partners(&self) -> &[String] {
        &self.partners
    }

    pub fn rooms(&self) -> &RoomsView {
        &self.rooms
    }
}

const CHAT_MESSAGE_LIMIT: usize = 16 * 1024;

async fn insert_chat(
    executor: impl sqlx::MySqlExecutor<'_>,
    kind: ConversationKind,
    target: &str,
    sender: String,
    mut message: String,
    timestamp: i64,
) -> Result<ChatMessage, sqlx::Error> {
    message.truncate(message.floor_char_boundary(CHAT_MESSAGE_LIMIT));
    let result = sqlx::query(
        "INSERT INTO chat_messages (kind, target, sender, message, timestamp) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(kind.as_str())
    .bind(target)
    .bind(&sender)
    .bind(&message)
    .bind(timestamp)
    .execute(executor)
    .await?;
    Ok(ChatMessage {
        id: result.last_insert_id(),
        sender,
        message,
        timestamp,
    })
}

fn outgoing_text(message: &str) -> String {
    message.replace('\r', "").replace('\n', " ")
}

async fn load_chat(
    pool: &MySqlPool,
    kind: ConversationKind,
    target: &str,
    limit: u32,
) -> Vec<ChatMessage> {
    let mut messages: Vec<ChatMessage> = sqlx::query(
        "SELECT id, sender, message, timestamp FROM chat_messages
         WHERE kind = ? AND target = ? ORDER BY id DESC LIMIT ?",
    )
    .bind(kind.as_str())
    .bind(target)
    .bind(limit)
    .fetch_all(pool)
    .await
    .expect("load chat")
    .into_iter()
    .map(|row| ChatMessage {
        id: row.get(0),
        sender: row.get(1),
        message: row.get(2),
        timestamp: row.get(3),
    })
    .collect();
    messages.reverse();
    messages
}

async fn load_read_mark(
    executor: impl sqlx::MySqlExecutor<'_>,
    kind: ConversationKind,
    target: &str,
) -> Result<u64, sqlx::Error> {
    let row = sqlx::query("SELECT message_id FROM chat_read_marks WHERE kind = ? AND target = ?")
        .bind(kind.as_str())
        .bind(target)
        .fetch_optional(executor)
        .await?;
    Ok(row.map_or(0, |row| row.get(0)))
}

async fn advance_read_mark(
    pool: &MySqlPool,
    kind: ConversationKind,
    target: &str,
    message_id: u64,
) -> Result<u64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO chat_read_marks (kind, target, message_id) VALUES (?, ?, ?)
         ON DUPLICATE KEY UPDATE message_id = GREATEST(message_id, VALUES(message_id))",
    )
    .bind(kind.as_str())
    .bind(target)
    .bind(message_id)
    .execute(&mut *tx)
    .await?;
    let stored = load_read_mark(&mut *tx, kind, target).await?;
    tx.commit().await?;
    Ok(stored)
}

fn record_private_message(app: &App, username: &str, message: ChatMessage) {
    let mut data = app.projection.write();
    if !data.chat.partners.iter().any(|user| user == username) {
        data.chat.partners.push(username.to_owned());
    }
    data.broadcast(AppEvent::PrivateMessage {
        username: username.to_owned(),
        message,
    });
}

async fn store_private_message(
    app: &App,
    partner: &str,
    sender: String,
    text: String,
    timestamp: i64,
) -> Result<ChatMessage, sqlx::Error> {
    let mut tx = app.db.begin().await?;
    let message = insert_chat(
        &mut *tx,
        ConversationKind::Private,
        partner,
        sender,
        text,
        timestamp,
    )
    .await?;
    db::add_to_list(&mut *tx, "chat", partner).await?;
    tx.commit().await?;
    Ok(message)
}

pub async fn private_message_received(
    app: &Arc<App>,
    username: String,
    message: String,
    timestamp: u32,
) {
    let _mutation = app.list_mutation.lock().await;
    let sender = username.clone();
    let message = store_private_message(app, &username, sender, message, timestamp as i64)
        .await
        .unwrap_or_else(|error| db::fatal(error));
    if let Some(keys) = app.settings.pushover_private_messages() {
        app.pushover.notify(
            keys,
            &format!("Private message from {username}"),
            &message.message,
        );
    }
    record_private_message(app, &username, message);
    behavior::message_received(app, &username).await;
}

pub async fn room_message_received(app: &App, room: String, username: String, message: String) {
    if !app.projection.read().chat.rooms.joined.contains_key(&room) {
        tracing::debug!(
            room,
            username,
            "message for a room we have not joined, dropping"
        );
        return;
    }
    let message = insert_chat(
        &app.db,
        ConversationKind::Room,
        &room,
        username,
        message,
        now(),
    )
    .await
    .unwrap_or_else(|error| db::fatal(error));
    app.projection
        .write()
        .broadcast(AppEvent::RoomMessage { room, message });
}

pub fn room_list(app: &App, rooms: Vec<(String, u32)>) {
    let mut data = app.projection.write();
    data.chat.rooms.available = rooms
        .into_iter()
        .map(|(name, users)| RoomEntry { name, users })
        .collect();
    data.chat
        .rooms
        .available
        .sort_by_key(|room| std::cmp::Reverse(room.users));
    let event = AppEvent::RoomList {
        rooms: data.chat.rooms.available.clone(),
    };
    data.broadcast(event);
}

pub async fn room_joined(app: &App, room: String, users: Vec<UserData>) {
    let _mutation = app.list_mutation.lock().await;
    db::add_to_list(&app.db, "room", &room)
        .await
        .unwrap_or_else(|error| db::fatal(error));
    let mut data = app.projection.write();
    let view = RoomView {
        users: users.into_iter().map(room_user_view).collect(),
    };
    data.broadcast(AppEvent::RoomJoined {
        room: room.clone(),
        users: view.users.clone(),
    });
    data.chat.rooms.joined.insert(room, view);
}

pub async fn room_left(app: &App, room: String) {
    let _mutation = app.list_mutation.lock().await;
    db::remove_from_list(&app.db, "room", &room)
        .await
        .unwrap_or_else(|error| db::fatal(error));
    let mut data = app.projection.write();
    data.chat.rooms.joined.remove(&room);
    data.broadcast(AppEvent::RoomLeft { room });
}

pub fn room_user_joined(app: &App, room: String, user: UserData) {
    let mut data = app.projection.write();
    let Some(view) = data.chat.rooms.joined.get_mut(&room) else {
        tracing::debug!(
            room,
            username = user.username,
            "join of a room we have not joined, dropping"
        );
        return;
    };
    let user = room_user_view(user);
    match view
        .users
        .iter_mut()
        .find(|member| member.username == user.username)
    {
        Some(member) => *member = user.clone(),
        None => view.users.push(user.clone()),
    }
    data.broadcast(AppEvent::RoomUser { room, user });
}

pub fn room_user_left(app: &App, room: String, username: String) {
    let mut data = app.projection.write();
    let Some(view) = data.chat.rooms.joined.get_mut(&room) else {
        tracing::debug!(
            room,
            username,
            "leave of a room we have not joined, dropping"
        );
        return;
    };
    view.users.retain(|member| member.username != username);
    data.broadcast(AppEvent::RoomUserLeft { room, username });
}

pub fn room_user_stats(app: &App, username: &str, stats: &UserStats) {
    update_room_user(app, username, |user| user.stats = stats.clone());
}

pub fn room_user_status(app: &App, username: &str, status: Option<UserStatus>) {
    if matches!(status, Some(UserStatus::Online | UserStatus::Away)) {
        update_room_user(app, username, |user| {
            user.status = status_string(status).into();
        });
    }
}

fn update_room_user(app: &App, username: &str, apply: impl Fn(&mut RoomUserView)) {
    let mut data = app.projection.write();
    let mut updated = Vec::new();
    for (room, view) in &mut data.chat.rooms.joined {
        if let Some(user) = view.users.iter_mut().find(|user| user.username == username) {
            apply(user);
            updated.push(AppEvent::RoomUser {
                room: room.clone(),
                user: user.clone(),
            });
        }
    }
    for event in updated {
        data.broadcast(event);
    }
}

pub fn server_disconnected(data: &mut ProjectionWriter<'_>) {
    let rooms: Vec<String> = data.chat.rooms.joined.keys().cloned().collect();
    for room in rooms {
        data.chat.rooms.joined.remove(&room);
        data.broadcast(AppEvent::RoomLeft { room });
    }
    data.chat.rooms.available.clear();
    data.broadcast(AppEvent::RoomList { rooms: Vec::new() });
}

pub(super) fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/api/chats", get(list_chats))
        .route(
            "/api/chats/{username}",
            get(chat_history)
                .post(send_private_message)
                .delete(close_chat),
        )
        .route("/api/chats/{username}/open", post(open_chat))
        .route("/api/read_marks", post(mark_read))
        .route("/api/rooms", get(rooms))
        .route("/api/rooms/join", post(join_room))
        .route("/api/rooms/leave", post(leave_room))
        .route(
            "/api/rooms/{room}/messages",
            get(room_history).post(say_room),
        )
}

const HISTORY_LIMIT_MAX: u32 = 1000;

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default = "default_limit")]
    limit: u32,
}

fn default_limit() -> u32 {
    100
}

async fn list_chats(State(app): State<Arc<App>>) -> Json<serde_json::Value> {
    let data = app.projection.read();
    Json(json!({ "chats": data.chat.partners() }))
}

async fn open_chat(
    State(app): State<Arc<App>>,
    Path(username): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let _mutation = app.list_mutation.lock().await;
    db::add_to_list(&app.db, "chat", &username)
        .await
        .map_err(api::db_failed)?;
    let mut data = app.projection.write();
    if !data.chat.partners.contains(&username) {
        data.chat.partners.push(username.clone());
    }
    data.broadcast(AppEvent::ChatOpened { username });
    Ok(StatusCode::ACCEPTED)
}

async fn close_chat(
    State(app): State<Arc<App>>,
    Path(username): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let _mutation = app.list_mutation.lock().await;
    db::remove_from_list(&app.db, "chat", &username)
        .await
        .map_err(api::db_failed)?;
    let mut data = app.projection.write();
    data.chat.partners.retain(|user| user != &username);
    data.broadcast(AppEvent::ChatClosed { username });
    Ok(StatusCode::ACCEPTED)
}

async fn chat_history(
    State(app): State<Arc<App>>,
    Path(username): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> impl IntoResponse {
    if query.limit > HISTORY_LIMIT_MAX {
        return api::limit_rejected(query.limit, HISTORY_LIMIT_MAX);
    }
    let messages = load_chat(&app.db, ConversationKind::Private, &username, query.limit).await;
    let read_mark = load_read_mark(&app.db, ConversationKind::Private, &username)
        .await
        .expect("load read mark");
    Json(json!({ "username": username, "messages": messages, "read_mark": read_mark }))
        .into_response()
}

#[derive(Deserialize)]
struct ReadMarkBody {
    kind: ConversationKind,
    target: String,
    message_id: u64,
}

async fn mark_read(
    State(app): State<Arc<App>>,
    Json(body): Json<ReadMarkBody>,
) -> Result<StatusCode, StatusCode> {
    let _mutation = app.list_mutation.lock().await;
    let message_id = advance_read_mark(&app.db, body.kind, &body.target, body.message_id)
        .await
        .map_err(api::db_failed)?;
    app.projection.write().broadcast(AppEvent::ReadMark {
        kind: body.kind,
        target: body.target,
        message_id,
    });
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct MessageBody {
    message: String,
}

async fn send_private_message(
    State(app): State<Arc<App>>,
    Path(username): Path<String>,
    Json(body): Json<MessageBody>,
) -> Result<StatusCode, StatusCode> {
    api::require_login(&app)?;
    if body.message.len() > CHAT_MESSAGE_LIMIT {
        return Err(StatusCode::BAD_REQUEST);
    }
    let _mutation = app.list_mutation.lock().await;
    let sender = app.projection.read().session.username.clone();
    let text = outgoing_text(&body.message);
    let message = store_private_message(&app, &username, sender, text, now())
        .await
        .map_err(api::db_failed)?;
    app.client
        .send_private_message(&username, &message.message)
        .await;
    record_private_message(&app, &username, message);
    Ok(StatusCode::ACCEPTED)
}

async fn rooms(State(app): State<Arc<App>>) -> Json<serde_json::Value> {
    let data = app.projection.read();
    Json(json!({ "rooms": data.chat.rooms() }))
}

#[derive(Deserialize)]
struct RoomBody {
    room: String,
}

async fn join_room(
    State(app): State<Arc<App>>,
    Json(body): Json<RoomBody>,
) -> Result<StatusCode, StatusCode> {
    api::require_login(&app)?;
    if body.room.len() > USERNAME_LIMIT {
        return Err(StatusCode::BAD_REQUEST);
    }
    app.client.join_room(&body.room).await;
    Ok(StatusCode::ACCEPTED)
}

async fn leave_room(
    State(app): State<Arc<App>>,
    Json(body): Json<RoomBody>,
) -> Result<StatusCode, StatusCode> {
    api::require_login(&app)?;
    let _mutation = app.list_mutation.lock().await;
    db::remove_from_list(&app.db, "room", &body.room)
        .await
        .map_err(api::db_failed)?;
    app.client.leave_room(&body.room).await;
    Ok(StatusCode::ACCEPTED)
}

async fn room_history(
    State(app): State<Arc<App>>,
    Path(room): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> impl IntoResponse {
    if query.limit > HISTORY_LIMIT_MAX {
        return api::limit_rejected(query.limit, HISTORY_LIMIT_MAX);
    }
    let messages = load_chat(&app.db, ConversationKind::Room, &room, query.limit).await;
    let read_mark = load_read_mark(&app.db, ConversationKind::Room, &room)
        .await
        .expect("load read mark");
    let users = {
        let data = app.projection.read();
        data.chat
            .rooms
            .joined
            .get(&room)
            .map(|view| view.users.clone())
            .unwrap_or_default()
    };
    Json(json!({ "room": room, "messages": messages, "users": users, "read_mark": read_mark }))
        .into_response()
}

async fn say_room(
    State(app): State<Arc<App>>,
    Path(room): Path<String>,
    Json(body): Json<MessageBody>,
) -> Result<StatusCode, StatusCode> {
    api::require_login(&app)?;
    if body.message.len() > CHAT_MESSAGE_LIMIT {
        return Err(StatusCode::BAD_REQUEST);
    }
    app.client
        .say_room(&room, &outgoing_text(&body.message))
        .await;
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::outgoing_text;

    #[test]
    fn outgoing_text_drops_carriage_returns_and_flattens_newlines() {
        assert_eq!(outgoing_text("one\r\ntwo\nthree\r"), "one two three");
        assert_eq!(outgoing_text("plain"), "plain");
    }
}
