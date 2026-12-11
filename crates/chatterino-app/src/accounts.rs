//! Saved Twitch accounts. Tokens live in the OS keychain (Windows
//! Credential Manager, macOS Keychain, Secret Service on Linux); only the
//! login name is stored in the app's settings.

const SERVICE: &str = "chatterino-rust";

/// A logged-in account.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub login: String,
    pub token: String,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("login", &self.login)
            .finish_non_exhaustive()
    }
}

/// Reads the token for `login` from the keychain.
pub fn load(login: &str) -> Option<Account> {
    let entry = keyring::Entry::new(SERVICE, login).ok()?;
    match entry.get_password() {
        Ok(token) => Some(Account {
            login: login.to_owned(),
            token,
        }),
        Err(err) => {
            tracing::warn!("could not read token for {login}: {err}");
            None
        }
    }
}

/// Saves the account's token in the keychain.
pub fn save(account: &Account) -> Result<(), String> {
    keyring::Entry::new(SERVICE, &account.login)
        .and_then(|e| e.set_password(&account.token))
        .map_err(|e| e.to_string())
}

/// Removes the account's token from the keychain.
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
        token: chatterino_twitch::auth::clean_token(&token),
    })
}
