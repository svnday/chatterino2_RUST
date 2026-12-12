//! The IVR API, which the user card asks for a user's sub age.
//!
//! Ported from `src/providers/IvrApi.cpp` and `IvrApi.hpp`.

use serde_json::Value;

use crate::{FetchError, get_text};

const BASE_URL: &str = "https://api.ivr.fi/v2/";

/// `IvrSubage`: how long a user has been subscribed to a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subage {
    pub is_sub_hidden: bool,
    pub is_subbed: bool,
    pub sub_tier: String,
    pub total_sub_months: i64,
}

impl Subage {
    pub fn from_json(root: &Value) -> Self {
        let meta = root.get("meta").filter(|m| !m.is_null());
        Self {
            is_sub_hidden: root
                .get("statusHidden")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            is_subbed: meta.is_some(),
            sub_tier: meta
                .and_then(|m| m.get("tier"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            total_sub_months: root
                .get("cumulative")
                .and_then(|c| c.get("months"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
        }
    }

    /// The user card's sub age line (`UserInfoPopup::updateUserData`), or
    /// `None` when there is nothing to show.
    pub fn label(&self) -> Option<String> {
        if self.is_sub_hidden {
            Some("Subscription status hidden".to_owned())
        } else if self.is_subbed {
            Some(format!(
                "★ Tier {} - Subscribed for {} months",
                self.sub_tier, self.total_sub_months
            ))
        } else if self.total_sub_months != 0 {
            Some(format!(
                "★ Previously subscribed for {} months",
                self.total_sub_months
            ))
        } else {
            None
        }
    }
}

/// `IvrApi::getSubage`: `GET twitch/subage/{user}/{channel}`.
pub async fn get_subage(
    client: &reqwest::Client,
    user: &str,
    channel: &str,
) -> Result<Subage, FetchError> {
    let url = format!("{BASE_URL}twitch/subage/{user}/{channel}");
    let text = get_text(client, &url, |r| r).await?;
    Ok(Subage::from_json(&serde_json::from_str(&text)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn labels_sub_ages() {
        let subbed = Subage::from_json(&json!({
            "statusHidden": false,
            "meta": {"tier": "1"},
            "cumulative": {"months": 14}
        }));
        assert_eq!(
            subbed.label().as_deref(),
            Some("★ Tier 1 - Subscribed for 14 months")
        );
        let past = Subage::from_json(&json!({"meta": null, "cumulative": {"months": 3}}));
        assert_eq!(
            past.label().as_deref(),
            Some("★ Previously subscribed for 3 months")
        );
        let hidden = Subage::from_json(&json!({"statusHidden": true, "meta": null}));
        assert_eq!(
            hidden.label().as_deref(),
            Some("Subscription status hidden")
        );
        let never = Subage::from_json(&json!({"meta": null, "cumulative": {"months": 0}}));
        assert_eq!(never.label(), None);
    }
}
