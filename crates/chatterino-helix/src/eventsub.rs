//! EventSub subscriptions over Helix (`Helix::createEventSubSubscription`
//! and `Helix::deleteEventSubSubscription`).

use std::collections::BTreeMap;

use reqwest::Method;

use crate::{Error, ErrorKind, Helix, starts_with_ci, warn_unexpected_status};

/// `eventsub::SubscriptionRequest`: what to subscribe to, for which user.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SubscriptionRequest {
    pub subscription_type: String,
    pub subscription_version: String,
    /// The Twitch user whose token makes the subscription.
    pub owner_user_id: String,
    pub conditions: BTreeMap<String, String>,
}

impl std::fmt::Display for SubscriptionRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}.v{}",
            self.subscription_type, self.subscription_version
        )?;
        for (key, value) in &self.conditions {
            write!(f, " {key}={value}")?;
        }
        Ok(())
    }
}

impl Helix {
    /// `Helix::createEventSubSubscription`: subscribes a websocket session;
    /// returns the subscription's ID.
    /// <https://dev.twitch.tv/docs/api/reference#create-eventsub-subscription>
    pub async fn create_eventsub_subscription(
        &self,
        request: &SubscriptionRequest,
        session_id: &str,
    ) -> Result<String, Error> {
        let body = serde_json::json!({
            "type": request.subscription_type,
            "version": request.subscription_version,
            "condition": request.conditions,
            "transport": { "method": "websocket", "session_id": session_id },
        });
        let response = self
            .send(
                self.request(Method::POST, "eventsub/subscriptions", &[])
                    .json(&body),
            )
            .await
            .map_err(|f| {
                f.into_error(|status, message| match status {
                    400 if starts_with_ci(
                        message,
                        "websocket transport session does not exist",
                    ) =>
                    {
                        ErrorKind::NoSession
                    }
                    400 => ErrorKind::BadRequest,
                    401 => ErrorKind::UserNotAuthorized,
                    403 => ErrorKind::Forbidden,
                    409 => ErrorKind::ConflictingOperation,
                    429 => ErrorKind::Ratelimited,
                    _ => ErrorKind::Forwarded,
                })
            })?;
        warn_unexpected_status("creating eventsub subscription", response.status, 202);
        let json: serde_json::Value = serde_json::from_str(&response.body).unwrap_or_default();
        Ok(json["data"][0]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    /// `Helix::deleteEventSubSubscription`.
    pub async fn delete_eventsub_subscription(&self, subscription_id: &str) -> Result<(), Error> {
        let response = self
            .send(self.request(
                Method::DELETE,
                "eventsub/subscriptions",
                &[("id", subscription_id)],
            ))
            .await
            .map_err(|f| {
                f.into_error(|status, message| {
                    if message.is_empty() && status == 500 {
                        ErrorKind::Unknown
                    } else {
                        ErrorKind::Forwarded
                    }
                })
            })?;
        warn_unexpected_status("deleting eventsub subscription", response.status, 204);
        Ok(())
    }
}
