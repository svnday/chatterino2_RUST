//! EventSub WebSocket messages (`lib/twitch-eventsub-ws` `Session::handleMessage`).

use chrono::{DateTime, Utc};
use serde_json::Value;

/// One notification for a subscription.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub subscription_type: String,
    pub subscription_version: String,
    /// `metadata.message_timestamp`.
    pub timestamp: DateTime<Utc>,
    /// `payload.event`.
    pub event: Value,
}

/// A websocket message from Twitch.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    /// `session_welcome`: the session ID, and how long Twitch may stay
    /// silent before the connection counts as dead.
    Welcome {
        session_id: String,
        keepalive_seconds: Option<u64>,
    },
    Keepalive,
    /// `session_reconnect`: move to this URL; subscriptions carry over.
    Reconnect {
        url: Option<String>,
    },
    Notification(Notification),
    /// `revocation`: Twitch dropped a subscription.
    Revocation {
        subscription_type: String,
    },
}

/// Parses a websocket text message. `None` for anything unexpected.
pub fn parse(text: &str) -> Option<Frame> {
    let json: Value = serde_json::from_str(text).ok()?;
    let metadata = json.get("metadata")?;
    let payload = json.get("payload")?;
    let str_of = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    match metadata.get("message_type")?.as_str()? {
        "session_welcome" => {
            let session = payload.get("session")?;
            Some(Frame::Welcome {
                session_id: str_of(session, "id")?,
                keepalive_seconds: session
                    .get("keepalive_timeout_seconds")
                    .and_then(Value::as_u64),
            })
        }
        "session_keepalive" => Some(Frame::Keepalive),
        "session_reconnect" => Some(Frame::Reconnect {
            url: payload
                .get("session")
                .and_then(|s| str_of(s, "reconnect_url")),
        }),
        "notification" => {
            let timestamp = str_of(metadata, "message_timestamp")
                .and_then(|t| DateTime::parse_from_rfc3339(&t).ok())
                .map_or_else(Utc::now, |t| t.with_timezone(&Utc));
            Some(Frame::Notification(Notification {
                subscription_type: str_of(metadata, "subscription_type")?,
                subscription_version: str_of(metadata, "subscription_version")?,
                timestamp,
                event: payload.get("event")?.clone(),
            }))
        }
        "revocation" => Some(Frame::Revocation {
            subscription_type: str_of(metadata, "subscription_type").unwrap_or_default(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome() {
        let text = r#"{"metadata":{"message_id":"1","message_type":"session_welcome","message_timestamp":"2023-07-19T14:56:51.634234626Z"},"payload":{"session":{"id":"AQoQexAWVYKSTIu4ec_2VAxyuhAB","status":"connected","connected_at":"2023-07-19T14:56:51.616329898Z","keepalive_timeout_seconds":10,"reconnect_url":null}}}"#;
        assert_eq!(
            parse(text),
            Some(Frame::Welcome {
                session_id: "AQoQexAWVYKSTIu4ec_2VAxyuhAB".into(),
                keepalive_seconds: Some(10),
            })
        );
    }

    #[test]
    fn reconnect_and_keepalive() {
        let text = r#"{"metadata":{"message_type":"session_reconnect"},"payload":{"session":{"id":"x","reconnect_url":"wss://eventsub.wss.twitch.tv?reconnect=1"}}}"#;
        assert_eq!(
            parse(text),
            Some(Frame::Reconnect {
                url: Some("wss://eventsub.wss.twitch.tv?reconnect=1".into())
            })
        );
        assert_eq!(
            parse(r#"{"metadata":{"message_type":"session_keepalive"},"payload":{}}"#),
            Some(Frame::Keepalive)
        );
    }

    #[test]
    fn notification() {
        let text = r#"{"metadata":{"message_type":"notification","message_timestamp":"2025-02-01T12:02:16.005Z","subscription_type":"channel.moderate","subscription_version":"2"},"payload":{"subscription":{},"event":{"action":"clear"}}}"#;
        let Some(Frame::Notification(n)) = parse(text) else {
            panic!("not a notification");
        };
        assert_eq!(n.subscription_type, "channel.moderate");
        assert_eq!(n.subscription_version, "2");
        assert_eq!(n.event["action"], "clear");
        assert_eq!(n.timestamp.timestamp(), 1_738_411_336);
    }

    #[test]
    fn garbage() {
        assert_eq!(parse("nope"), None);
        assert_eq!(
            parse(r#"{"metadata":{"message_type":"other"},"payload":{}}"#),
            None
        );
    }
}
