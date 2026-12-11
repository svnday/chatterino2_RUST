use chatterino_twitch::{Badge, ChatMessage, EmoteRange};
use chrono::{DateTime, Local, TimeZone, Utc};

use crate::color;

/// An RGB color the UI can draw directly.
pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// A message a user wrote.
    Chat,
    /// A line from Twitch or from Chatterino itself (timeouts, notices, sub text).
    System,
}

/// A message ready to display.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub kind: MessageKind,
    pub id: Option<String>,
    pub time: DateTime<Local>,
    pub sender_login: Option<String>,
    pub display_name: String,
    /// The name color, already adjusted to be readable on a dark background.
    pub name_color: Rgb,
    pub badges: Vec<Badge>,
    pub emotes: Vec<EmoteRange>,
    pub text: String,
    pub is_action: bool,
    pub reply_to: Option<String>,
    /// Shown with a highlight background (subs, resubs, announcements).
    pub highlighted: bool,
    /// Greyed out after a timeout, ban or deletion.
    pub disabled: bool,
    pub deleted: bool,
    /// The "disconnected" line, replaced by "reconnected" on reconnect.
    pub disconnected_marker: bool,
}

impl Message {
    pub fn from_chat(m: &ChatMessage) -> Self {
        let time = m
            .timestamp_ms
            .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
            .map_or_else(Local::now, |t| t.with_timezone(&Local));
        let base = m.color.map(|c| [c.r, c.g, c.b]);
        Self {
            kind: MessageKind::Chat,
            id: m.id.clone(),
            time,
            sender_login: Some(m.sender_login.clone()),
            display_name: m.display_name.clone(),
            name_color: color::readable_on_dark(
                base.unwrap_or_else(|| color::default_for(&m.sender_login)),
            ),
            badges: m.badges.clone(),
            emotes: m.emotes.clone(),
            text: m.text.clone(),
            is_action: m.is_action,
            reply_to: m.reply_parent.as_ref().map(|p| p.display_name.clone()),
            highlighted: false,
            disabled: false,
            deleted: false,
            disconnected_marker: false,
        }
    }

    pub fn system(text: &str) -> Self {
        Self {
            kind: MessageKind::System,
            id: None,
            time: Local::now(),
            sender_login: None,
            display_name: String::new(),
            name_color: [180, 180, 180],
            badges: Vec::new(),
            emotes: Vec::new(),
            text: text.to_owned(),
            is_action: false,
            reply_to: None,
            highlighted: false,
            disabled: false,
            deleted: false,
            disconnected_marker: false,
        }
    }
}
