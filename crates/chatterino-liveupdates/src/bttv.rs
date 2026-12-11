//! BetterTTV live updates (`wss://sockets.betterttv.net/ws`).
//!
//! Ported from `providers/bttv/BttvLiveUpdates.cpp` and
//! `liveupdates/BttvLiveUpdateClient.cpp`, `BttvLiveUpdateMessages.cpp`,
//! `BttvLiveUpdateSubscription.cpp`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::pool::{Pool, Protocol};

/// `BTTV_LIVE_UPDATES_URL`.
pub const URL: &str = "wss://sockets.betterttv.net/ws";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subscription {
    /// `BttvLiveUpdateSubscriptionChannel`: `join_channel`/`part_channel`.
    Channel { twitch_id: String },
    /// `BttvLiveUpdateBroadcastMe`: tells BTTV we're here, so it looks up
    /// our badge for everyone else.
    BroadcastMe { twitch_id: String, user_id: String },
}

impl Subscription {
    fn encode(&self, subscribe: bool) -> String {
        match self {
            Self::Channel { twitch_id } => json!({
                "name": if subscribe { "join_channel" } else { "part_channel" },
                "data": { "name": format!("twitch:{twitch_id}") },
            }),
            Self::BroadcastMe { twitch_id, user_id } => json!({
                "name": "broadcast_me",
                "data": {
                    "provider": "twitch",
                    "providerId": user_id,
                    "channel": format!("twitch:{twitch_id}"),
                },
            }),
        }
        .to_string()
    }
}

/// What BTTV tells us.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// `emote_create`; `emote` is the emote JSON (`id`, `code`, `user`).
    EmoteAdded { channel_id: String, emote: Value },
    /// `emote_update`.
    EmoteUpdated { channel_id: String, emote: Value },
    /// `emote_delete`.
    EmoteRemoved {
        channel_id: String,
        emote_id: String,
    },
    /// `lookup_user` with a badge.
    UserBadge { user_id: String, badge: Value },
}

/// `tryParseChannelId`: `twitch:123` → `123`.
fn channel_id(data: &Value) -> Option<String> {
    data.get("channel")?
        .as_str()?
        .strip_prefix("twitch:")
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn str_field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `BttvLiveUpdateClient::onMessage`: the event in one message, if it is
/// one we know and it validates.
pub fn parse(text: &str) -> Option<Event> {
    let json: Value = serde_json::from_str(text).ok()?;
    let data = json.get("data").cloned().unwrap_or(Value::Null);
    match str_field(&json, "name") {
        name @ ("emote_create" | "emote_update") => {
            // BttvLiveUpdateEmoteUpdateAddMessage::validate
            let channel_id = channel_id(&data)?;
            let emote = data.get("emote").filter(|e| e.is_object())?.clone();
            if str_field(&emote, "id").is_empty() || str_field(&emote, "code").is_empty() {
                return None;
            }
            Some(if name == "emote_create" {
                Event::EmoteAdded { channel_id, emote }
            } else {
                Event::EmoteUpdated { channel_id, emote }
            })
        }
        "emote_delete" => {
            let channel_id = channel_id(&data)?;
            let emote_id = str_field(&data, "emoteId");
            (!emote_id.is_empty()).then(|| Event::EmoteRemoved {
                channel_id,
                emote_id: emote_id.to_owned(),
            })
        }
        "lookup_user" => {
            let user_id = str_field(&data, "providerId");
            let badge = data
                .get("badge")
                .filter(|b| b.as_object().is_some_and(|o| !o.is_empty()))?;
            (!user_id.is_empty()).then(|| Event::UserBadge {
                user_id: user_id.to_owned(),
                badge: badge.clone(),
            })
        }
        _ => None,
    }
}

pub struct Bttv;

impl Protocol for Bttv {
    type Subscription = Subscription;
    type Event = Event;
    type Connection = ();

    fn new_connection(&self) {}

    fn encode_subscribe(&self, sub: &Subscription) -> String {
        sub.encode(true)
    }

    fn encode_unsubscribe(&self, sub: &Subscription) -> String {
        sub.encode(false)
    }

    fn on_message(&self, _conn: &mut (), text: &str, _now: Instant) -> (Vec<Event>, bool) {
        (parse(text).into_iter().collect(), false)
    }
}

/// `BttvLiveUpdates`: joins channels once each.
#[derive(Clone)]
pub struct BttvLiveUpdates {
    pool: Pool<Bttv>,
    joined: Arc<Mutex<HashSet<String>>>,
}

impl BttvLiveUpdates {
    /// Connects lazily to `url` ([`URL`] normally).
    pub fn start(url: &str) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (pool, events) = Pool::start(url, Bttv);
        (
            Self {
                pool,
                joined: Arc::default(),
            },
            events,
        )
    }

    /// `joinChannel`: `user_id` is ours, empty when anonymous.
    pub fn join_channel(&self, channel_id: &str, user_id: &str) {
        let new = self
            .joined
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(channel_id.to_owned());
        if new {
            self.pool.subscribe(Subscription::Channel {
                twitch_id: channel_id.to_owned(),
            });
            self.pool.subscribe(Subscription::BroadcastMe {
                twitch_id: channel_id.to_owned(),
                user_id: user_id.to_owned(),
            });
        }
    }

    /// `partChannel`.
    pub fn part_channel(&self, channel_id: &str) {
        let was = self
            .joined
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(channel_id);
        if was {
            self.pool.unsubscribe(Subscription::Channel {
                twitch_id: channel_id.to_owned(),
            });
        }
    }

    /// `broadcastMe`: sent when we chat, so others see our badge.
    pub fn broadcast_me(&self, channel_id: &str, user_id: &str) {
        self.pool.send_any(
            Subscription::BroadcastMe {
                twitch_id: channel_id.to_owned(),
                user_id: user_id.to_owned(),
            }
            .encode(true),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_subscriptions() {
        let join: Value = serde_json::from_str(
            &Subscription::Channel {
                twitch_id: "11148817".into(),
            }
            .encode(true),
        )
        .unwrap();
        assert_eq!(
            join,
            json!({"name": "join_channel", "data": {"name": "twitch:11148817"}})
        );
        let part: Value = serde_json::from_str(
            &Subscription::Channel {
                twitch_id: "1".into(),
            }
            .encode(false),
        )
        .unwrap();
        assert_eq!(part["name"], "part_channel");
        let me: Value = serde_json::from_str(
            &Subscription::BroadcastMe {
                twitch_id: "1".into(),
                user_id: "2".into(),
            }
            .encode(true),
        )
        .unwrap();
        assert_eq!(
            me,
            json!({"name": "broadcast_me", "data": {"provider": "twitch", "providerId": "2", "channel": "twitch:1"}})
        );
    }

    #[test]
    fn parses_messages() {
        assert_eq!(
            parse(
                r#"{"name":"emote_create","data":{"channel":"twitch:1","emote":{"id":"e","code":"c","user":{}}}}"#
            ),
            Some(Event::EmoteAdded {
                channel_id: "1".into(),
                emote: json!({"id": "e", "code": "c", "user": {}})
            })
        );
        assert!(matches!(
            parse(
                r#"{"name":"emote_update","data":{"channel":"twitch:1","emote":{"id":"e","code":"d"}}}"#
            ),
            Some(Event::EmoteUpdated { .. })
        ));
        assert_eq!(
            parse(r#"{"name":"emote_delete","data":{"channel":"twitch:1","emoteId":"e"}}"#),
            Some(Event::EmoteRemoved {
                channel_id: "1".into(),
                emote_id: "e".into()
            })
        );
        // Invalid: not a twitch channel, missing code, no badge, unknown.
        assert!(
            parse(r#"{"name":"emote_delete","data":{"channel":"yt:1","emoteId":"e"}}"#).is_none()
        );
        assert!(
            parse(r#"{"name":"emote_create","data":{"channel":"twitch:1","emote":{"id":"e"}}}"#)
                .is_none()
        );
        assert!(parse(r#"{"name":"lookup_user","data":{"providerId":"1"}}"#).is_none());
        assert!(matches!(
            parse(r#"{"name":"lookup_user","data":{"providerId":"1","badge":{"type":1}}}"#),
            Some(Event::UserBadge { .. })
        ));
        assert!(parse(r#"{"name":"other"}"#).is_none());
        assert!(parse("not json").is_none());
    }
}
