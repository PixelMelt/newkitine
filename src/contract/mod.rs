#[cfg(test)]
mod check;

use std::collections::HashMap;

use serde::Serialize;
use soulseek::types::{TransferDirection, TransferId};

use crate::settings::PublicSettings;

use super::chat::{ChatMessage, ConversationKind, RoomEntry, RoomUserView, RoomsView};
use super::interests::InterestsView;
use super::search::{SearchResponseView, SearchView};
use super::session::Status;
use super::transfers::TransferView;
use super::users::{BuddyView, UserInfoView};

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppEvent {
    Status {
        status: Status,
    },
    ConnCount {
        count: usize,
    },
    LoginFailed {
        reason: String,
        detail: Option<String>,
    },
    ServerMessage {
        message: String,
    },
    Relogged,
    Settings(Box<SettingsPayload>),
    Transfer {
        direction: TransferDirection,
        transfer: TransferView,
    },
    TransfersRemoved {
        direction: TransferDirection,
        ids: Vec<TransferId>,
    },
    SearchAdded {
        search: SearchView,
    },
    SearchResults {
        token: u32,
        response: SearchResponseView,
    },
    SearchRemoved {
        token: u32,
    },
    Wishlist {
        wishlist: Vec<String>,
    },
    Interests {
        interests: InterestsView,
    },
    Buddy {
        buddy: BuddyView,
    },
    BuddyRemoved {
        username: String,
    },
    Banned {
        users: Vec<String>,
    },
    Ignored {
        users: Vec<String>,
    },
    UserInfo {
        info: UserInfoView,
    },
    UserInfoRemoved {
        username: String,
    },
    BrowseLoaded {
        username: String,
        received_at: i64,
    },
    BrowseRemoved {
        username: String,
    },
    BrowseFailed {
        username: String,
    },
    FolderRequestFailed {
        username: String,
        directory: String,
    },
    PrivateMessage {
        username: String,
        message: ChatMessage,
    },
    ChatOpened {
        username: String,
    },
    ChatClosed {
        username: String,
    },
    ReadMark {
        kind: ConversationKind,
        target: String,
        message_id: u64,
    },
    RoomMessage {
        room: String,
        message: ChatMessage,
    },
    RoomList {
        rooms: Vec<RoomEntry>,
    },
    RoomJoined {
        room: String,
        users: Vec<RoomUserView>,
    },
    RoomLeft {
        room: String,
    },
    RoomUser {
        room: String,
        user: RoomUserView,
    },
    RoomUserLeft {
        room: String,
        username: String,
    },
}

#[derive(Serialize)]
pub struct Envelope<'a> {
    pub rev: u64,
    #[serde(flatten)]
    pub event: &'a AppEvent,
}

#[derive(Serialize)]
pub struct SettingsPayload {
    pub settings: PublicSettings,
    pub locked: Vec<&'static str>,
    pub gluetun: bool,
    pub webdav: Option<String>,
}

#[derive(Serialize)]
pub struct Snapshot<'a> {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub rev: u64,
    pub status: &'a Status,
    pub downloads: Vec<&'a TransferView>,
    pub uploads: Vec<&'a TransferView>,
    pub searches: &'a [SearchView],
    pub buddies: Vec<&'a BuddyView>,
    pub banned: &'a [String],
    pub ignored: &'a [String],
    pub wishlist: &'a [String],
    pub interests: &'a InterestsView,
    pub rooms: &'a RoomsView,
    pub chat_partners: &'a [String],
    pub browses: HashMap<&'a String, i64>,
    pub user_infos: Vec<&'a UserInfoView>,
    pub settings: SettingsPayload,
}
