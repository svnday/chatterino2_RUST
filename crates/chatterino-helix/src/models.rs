//! Helix response types, from the structs in the C++ `Helix.hpp`.
//! Missing fields default to empty, as `QJsonObject::value` does.

use serde::Deserialize;

/// `{ "data": [...] }`
#[derive(Debug, Deserialize)]
pub(crate) struct Data<T> {
    #[serde(default = "Vec::new")]
    pub data: Vec<T>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Pagination {
    pub cursor: Option<String>,
}

/// `{ "data": [...], "pagination": { "cursor": ... } }`
#[derive(Debug, Deserialize)]
pub(crate) struct Page<T> {
    #[serde(default = "Vec::new")]
    pub data: Vec<T>,
    #[serde(default)]
    pub pagination: Pagination,
}

/// `HelixUser`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct User {
    pub id: String,
    pub login: String,
    pub display_name: String,
    /// ISO 8601, e.g. `2016-12-14T20:32:28Z`.
    pub created_at: String,
    pub description: String,
    pub profile_image_url: String,
}

/// `HelixChannelFollower`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ChannelFollower {
    pub user_id: String,
    pub user_login: String,
    pub user_name: String,
    /// ISO 8601.
    pub followed_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct FollowersPage {
    pub total: u64,
    pub data: Vec<ChannelFollower>,
}

/// `HelixGetChannelFollowersResponse`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelFollowers {
    pub total: u64,
    /// The user asked about, if they follow.
    pub specified_follower: Option<ChannelFollower>,
}

/// `HelixStream`: a live stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Stream {
    pub id: String,
    pub user_id: String,
    pub user_login: String,
    pub user_name: String,
    pub game_id: String,
    pub game_name: String,
    /// `live`, or empty on error.
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub viewer_count: u64,
    /// ISO 8601.
    pub started_at: String,
    pub language: String,
    pub thumbnail_url: String,
    pub tags: Vec<String>,
}

/// `HelixGame`: a game or category.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Game {
    pub id: String,
    pub name: String,
    pub box_art_url: String,
}

/// `HelixChannel`: channel information.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ChannelInfo {
    #[serde(rename = "broadcaster_id")]
    pub user_id: String,
    #[serde(rename = "broadcaster_name")]
    pub name: String,
    #[serde(rename = "broadcaster_language")]
    pub language: String,
    pub game_id: String,
    pub game_name: String,
    pub title: String,
}

/// `HelixVip` (and `HelixModerator`, the same struct).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ChannelUser {
    pub user_id: String,
    pub user_name: String,
    pub user_login: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Chatter {
    pub user_login: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ChattersPage {
    pub data: Vec<Chatter>,
    pub total: u64,
    pub pagination: Pagination,
}

/// `HelixChatters`: chatter logins and Twitch's total count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chatters {
    pub chatters: std::collections::BTreeSet<String>,
    pub total: u64,
}
