//! Checking OAuth tokens with Twitch.

use std::time::Duration;

/// What Twitch says about a token.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct TokenInfo {
    pub login: String,
    pub user_id: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Seconds until the token expires, if it expires.
    #[serde(default)]
    pub expires_in: Option<u64>,
}

impl TokenInfo {
    /// Whether the token can read and send chat.
    pub fn can_chat(&self) -> bool {
        let has = |s: &str| self.scopes.iter().any(|x| x == s);
        has("chat:read") && has("chat:edit")
    }

    /// Scopes that chatting needs but the token lacks.
    pub fn missing_chat_scopes(&self) -> Vec<&'static str> {
        ["chat:read", "chat:edit"]
            .into_iter()
            .filter(|s| !self.scopes.iter().any(|x| x == s))
            .collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("the token is invalid or expired")]
    InvalidToken,
    #[error("could not reach Twitch: {0}")]
    Network(String),
    #[error("unexpected response from Twitch: {0}")]
    BadResponse(String),
}

/// Strips an `oauth:` prefix and whitespace that people often paste along.
pub fn clean_token(token: &str) -> String {
    token.trim().trim_start_matches("oauth:").trim().to_owned()
}

/// Asks Twitch who a token belongs to and what it may do.
///
/// See <https://dev.twitch.tv/docs/authentication/validate-tokens/>.
pub async fn validate_token(token: &str) -> Result<TokenInfo, AuthError> {
    crate::client::install_crypto_provider();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| AuthError::Network(e.to_string()))?;
    let response = http
        .get("https://id.twitch.tv/oauth2/validate")
        .header("Authorization", format!("OAuth {}", clean_token(token)))
        .send()
        .await
        .map_err(|e| AuthError::Network(e.to_string()))?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AuthError::InvalidToken);
    }
    if !response.status().is_success() {
        return Err(AuthError::BadResponse(response.status().to_string()));
    }
    response
        .json::<TokenInfo>()
        .await
        .map_err(|e| AuthError::BadResponse(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_tokens() {
        assert_eq!(clean_token("  oauth:abc123\n"), "abc123");
        assert_eq!(clean_token("abc123"), "abc123");
    }

    #[test]
    fn reports_missing_scopes() {
        let info = TokenInfo {
            login: "me".into(),
            user_id: "1".into(),
            client_id: String::new(),
            scopes: vec!["chat:read".into()],
            expires_in: None,
        };
        assert!(!info.can_chat());
        assert_eq!(info.missing_chat_scopes(), ["chat:edit"]);
    }
}
