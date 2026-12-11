//! Saved Twitch accounts. Tokens live in the OS keychain (Windows
//! Credential Manager, macOS Keychain, Secret Service on Linux); only the
//! login name is stored in the app's settings.

const SERVICE: &str = "chatterino-rust";

/// Chatterino's browser login page. After logging in with Twitch it shows
/// the login info to copy, which "Paste login info" reads from the clipboard.
pub const LOGIN_PAGE: &str = "https://chatterino.com/client_login";

/// A logged-in account.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub login: String,
    pub user_id: String,
    /// The Twitch application the token was issued to; Helix calls need it.
    pub client_id: String,
    pub token: String,
}

impl std::fmt::Debug for Account {
    // Never print the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("login", &self.login)
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

/// What is stored in the keychain entry.
#[derive(serde::Serialize, serde::Deserialize)]
struct Secret {
    token: String,
    #[serde(default)]
    user_id: String,
    #[serde(default)]
    client_id: String,
}

/// Reads the account for `login` from the keychain.
pub fn load(login: &str) -> Option<Account> {
    let entry = keyring::Entry::new(SERVICE, login).ok()?;
    let stored = match entry.get_password() {
        Ok(stored) => stored,
        Err(err) => {
            tracing::warn!("could not read token for {login}: {err}");
            return None;
        }
    };
    let secret: Secret = serde_json::from_str(&stored).ok()?;
    Some(Account {
        login: login.to_owned(),
        user_id: secret.user_id,
        client_id: secret.client_id,
        token: secret.token,
    })
}

/// Saves the account in the keychain.
pub fn save(account: &Account) -> Result<(), String> {
    let secret = Secret {
        token: account.token.clone(),
        user_id: account.user_id.clone(),
        client_id: account.client_id.clone(),
    };
    let json = serde_json::to_string(&secret).map_err(|e| e.to_string())?;
    keyring::Entry::new(SERVICE, &account.login)
        .and_then(|e| e.set_password(&json))
        .map_err(|e| e.to_string())
}

/// Removes the account from the keychain.
pub fn forget(login: &str) {
    if let Ok(entry) = keyring::Entry::new(SERVICE, login) {
        let _ = entry.delete_credential();
    }
}

/// An account from `TWITCH_LOGIN`/`TWITCH_TOKEN`, for development.
pub fn from_env() -> Option<Account> {
    let login = std::env::var("TWITCH_LOGIN").ok()?;
    let token = std::env::var("TWITCH_TOKEN").ok()?;
    (!login.is_empty() && !token.is_empty()).then(|| Account {
        login: login.to_lowercase(),
        user_id: String::new(),
        client_id: String::new(),
        token: chatterino_twitch::auth::clean_token(&token),
    })
}

/// Login info copied from [`LOGIN_PAGE`], in the same
/// `oauth_token=...;client_id=...;username=...;user_id=...` format the C++
/// Chatterino reads (`src/widgets/dialogs/LoginDialog.cpp`).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PastedLogin {
    pub oauth_token: String,
    pub client_id: String,
    pub username: String,
    pub user_id: String,
}

impl PastedLogin {
    /// Parses clipboard text. Returns the names of missing fields on failure.
    pub fn parse(text: &str) -> Result<Self, Vec<&'static str>> {
        let mut info = Self::default();
        for (key, value) in text
            .trim()
            .split(';')
            .filter_map(|part| part.split_once('='))
        {
            let value = value.trim().to_owned();
            match key.trim() {
                "oauth_token" => info.oauth_token = value,
                "client_id" => info.client_id = value,
                "username" => info.username = value,
                "user_id" => info.user_id = value,
                other => tracing::warn!("unknown key in login info: {other}"),
            }
        }
        let missing: Vec<&'static str> = [
            ("username", &info.username),
            ("user ID", &info.user_id),
            ("client ID", &info.client_id),
            ("OAuth token", &info.oauth_token),
        ]
        .into_iter()
        .filter(|(_, v)| v.is_empty())
        .map(|(name, _)| name)
        .collect();
        if missing.is_empty() {
            Ok(info)
        } else {
            Err(missing)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pasted_login_info() {
        let info = PastedLogin::parse(
            "oauth_token=abc123;client_id=cid;username=pajlada;user_id=11148817\n",
        )
        .unwrap();
        assert_eq!(info.oauth_token, "abc123");
        assert_eq!(info.client_id, "cid");
        assert_eq!(info.username, "pajlada");
        assert_eq!(info.user_id, "11148817");
    }

    #[test]
    fn reports_missing_fields() {
        assert_eq!(
            PastedLogin::parse("some random clipboard text"),
            Err(vec!["username", "user ID", "client ID", "OAuth token"])
        );
        assert_eq!(
            PastedLogin::parse("oauth_token=abc;username=me;user_id=1"),
            Err(vec!["client ID"])
        );
    }

    #[test]
    fn debug_hides_token() {
        let account = Account {
            login: "me".into(),
            user_id: "1".into(),
            client_id: "c".into(),
            token: "secret".into(),
        };
        assert!(!format!("{account:?}").contains("secret"));
    }
}
