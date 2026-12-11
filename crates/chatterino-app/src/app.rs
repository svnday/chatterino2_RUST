use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use chatterino_core::paths::Paths;
use chatterino_core::send::{SendLimiter, SendRefused, prepare_message};
use chatterino_core::{ChatState, Message};
use chatterino_providers::cache::DiskCache;
use chatterino_providers::twitch::HelixAuth;
use chatterino_twitch::{
    ClientConfig, ClientEvent, Credentials, RoomState, TwitchClient, TwitchEvent,
};
use eframe::egui;
use tokio::runtime::Handle;

use crate::accounts::{self, Account};
use crate::chat_view::ChatView;
use crate::emotes::EmoteLoader;
use crate::images::ImageStore;

const TABS_KEY: &str = "tabs";
/// Chatterino's `/behaviour/allowDuplicateMessages` setting, default on.
/// Becomes a real setting with the settings store.
const ALLOW_DUPLICATE_MESSAGES: bool = true;

/// What we save between launches. The token itself is in the keychain.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct SavedTabs {
    channels: Vec<String>,
    selected: usize,
    account: Option<String>,
}

/// Which tab of the login dialog is shown.
#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum LoginTab {
    #[default]
    Basic,
    Advanced,
}

/// State of the "Add new account" dialog, ported from
/// `src/widgets/dialogs/LoginDialog.cpp`.
#[derive(Default)]
struct LoginDialog {
    open: bool,
    tab: LoginTab,
    /// Set when the browser couldn't be opened, to show the link instead.
    browser_failed: bool,
    error: Option<String>,
    // Advanced tab fields.
    username: String,
    user_id: String,
    client_id: String,
    oauth_token: String,
}

pub struct ChatterinoApp {
    runtime: Handle,
    ctx: egui::Context,
    client: TwitchClient,
    events: Receiver<ClientEvent>,
    /// `None` when reading anonymously.
    account: Option<Account>,
    state: ChatState,
    selected: usize,
    new_channel: String,
    input: String,
    login: LoginDialog,
    limiter: SendLimiter,
    images: ImageStore,
    emotes: EmoteLoader,
    chat_view: ChatView,
}

impl ChatterinoApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        runtime: Handle,
        extra_channels: &[String],
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let saved: SavedTabs = cc
            .storage
            .and_then(|s| eframe::get_value(s, TABS_KEY))
            .unwrap_or_default();
        let account =
            accounts::from_env().or_else(|| saved.account.as_deref().and_then(accounts::load));

        let (client, events) = start_client(&runtime, &cc.egui_ctx, account.as_ref());
        let http = chatterino_providers::http_client();
        let images = ImageStore::new(
            runtime.clone(),
            http.clone(),
            cc.egui_ctx.clone(),
            disk_cache(&runtime),
        );
        let mut emotes = EmoteLoader::new(runtime.clone(), http, cc.egui_ctx.clone());
        emotes.set_auth(account.as_ref().and_then(helix_auth));
        emotes.load_globals();
        let mut app = Self {
            runtime,
            ctx: cc.egui_ctx.clone(),
            client,
            events,
            account,
            state: ChatState {
                status: "Connecting...".to_owned(),
                ..ChatState::default()
            },
            selected: 0,
            new_channel: String::new(),
            input: String::new(),
            login: LoginDialog::default(),
            limiter: SendLimiter::default(),
            images,
            emotes,
            chat_view: ChatView::default(),
        };
        for channel in &saved.channels {
            app.open_channel(channel);
        }
        app.selected = saved
            .selected
            .min(app.state.channels.len().saturating_sub(1));
        for channel in extra_channels {
            app.open_channel(channel);
        }
        app
    }

    /// Switches to another account (or anonymous) and rejoins every tab.
    fn switch_account(&mut self, account: Option<Account>) {
        self.client.shutdown();
        let (client, events) = start_client(&self.runtime, &self.ctx, account.as_ref());
        self.client = client;
        self.events = events;
        self.emotes.set_auth(account.as_ref().and_then(helix_auth));
        self.account = account;
        self.state.connected = false;
        self.state.status = "Connecting...".to_owned();
        for channel in &self.state.channels {
            let _ = self.client.join(&channel.name);
        }
    }

    /// Stores the account and switches to it, like `logInWithCredentials`
    /// in the C++ `LoginDialog.cpp`. Returns an error listing missing fields.
    fn log_in_with_credentials(
        &mut self,
        user_id: &str,
        username: &str,
        client_id: &str,
        oauth_token: &str,
    ) -> Result<(), String> {
        let missing: Vec<&str> = [
            ("Missing user ID", user_id),
            ("Missing username", username),
            ("Missing Client ID", client_id),
            ("Missing OAuth Token", oauth_token),
        ]
        .into_iter()
        .filter(|(_, v)| v.trim().is_empty())
        .map(|(msg, _)| msg)
        .collect();
        if !missing.is_empty() {
            return Err(missing.join("\n"));
        }
        let account = Account {
            login: username.trim().to_lowercase(),
            user_id: user_id.trim().to_owned(),
            client_id: client_id.trim().to_owned(),
            token: chatterino_twitch::auth::clean_token(oauth_token),
        };
        accounts::save(&account).map_err(|err| {
            format!("Could not save the account in the credential manager: {err}")
        })?;
        self.switch_account(Some(account));
        Ok(())
    }

    /// "Paste login info": reads the `oauth_token=...;client_id=...;...`
    /// text copied from the login page, then clears the clipboard so the
    /// credentials don't get pasted somewhere by accident.
    fn paste_login_info(&mut self) {
        let text = match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            Ok(text) => text,
            Err(err) => {
                self.login.error = Some(format!("Could not read the clipboard: {err}"));
                return;
            }
        };
        if let Ok(mut clipboard) = arboard::Clipboard::new() {
            let _ = clipboard.set_text(String::new());
        }
        let info = match accounts::PastedLogin::parse(&text) {
            Ok(info) => info,
            Err(missing) => {
                self.login.error = Some(format!(
                    "The clipboard doesn't contain login info (missing {}). Log in in the browser and press the copy button on the page first.",
                    missing.join(", ")
                ));
                return;
            }
        };
        match self.log_in_with_credentials(
            &info.user_id,
            &info.username,
            &info.client_id,
            &info.oauth_token,
        ) {
            Ok(()) => self.login = LoginDialog::default(),
            Err(err) => self.login.error = Some(err),
        }
    }

    fn log_out(&mut self) {
        if let Some(account) = &self.account {
            accounts::forget(&account.login);
        }
        self.switch_account(None);
    }

    fn login_window(&mut self) {
        if !self.login.open {
            return;
        }
        let mut open = true;
        let mut close = false;
        let mut paste = false;
        let mut add_user = false;
        egui::Window::new("Add new account")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .min_width(300.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&self.ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.login.tab, LoginTab::Basic, "Basic");
                    ui.selectable_value(&mut self.login.tab, LoginTab::Advanced, "Advanced");
                });
                ui.separator();
                match self.login.tab {
                    LoginTab::Basic => {
                        ui.horizontal(|ui| {
                            if ui.button("Log in (Opens in browser)").clicked() {
                                self.login.browser_failed =
                                    webbrowser::open(accounts::LOGIN_PAGE).is_err();
                            }
                            if ui.button("Paste login info").clicked() {
                                paste = true;
                            }
                        });
                        if self.login.browser_failed {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("An error occurred while attempting to open");
                                ui.hyperlink_to("the log in link", accounts::LOGIN_PAGE);
                                ui.label("- open it manually in your browser and proceed from there.");
                            });
                        }
                    }
                    LoginTab::Advanced => {
                        ui.label(
                            "1. Fill in your username\n2. Fill in your user ID\n3. Fill in your client ID\n4. Fill in your OAuth token\n5. Press Add user",
                        );
                        egui::Grid::new("advanced_login").num_columns(2).show(ui, |ui| {
                            ui.label("Username");
                            ui.text_edit_singleline(&mut self.login.username);
                            ui.end_row();
                            ui.label("User ID");
                            ui.text_edit_singleline(&mut self.login.user_id);
                            ui.end_row();
                            ui.label("Client ID");
                            ui.text_edit_singleline(&mut self.login.client_id);
                            ui.end_row();
                            ui.label("OAuth token");
                            ui.add(egui::TextEdit::singleline(&mut self.login.oauth_token).password(true));
                            ui.end_row();
                        });
                        let complete = [
                            &self.login.username,
                            &self.login.user_id,
                            &self.login.client_id,
                            &self.login.oauth_token,
                        ]
                        .iter()
                        .all(|f| !f.trim().is_empty());
                        ui.horizontal(|ui| {
                            if ui.add_enabled(complete, egui::Button::new("Add user")).clicked() {
                                add_user = true;
                            }
                            if ui.button("Clear fields").clicked() {
                                self.login.username.clear();
                                self.login.user_id.clear();
                                self.login.client_id.clear();
                                self.login.oauth_token.clear();
                            }
                        });
                    }
                }
                if let Some(err) = &self.login.error {
                    ui.colored_label(egui::Color32::from_rgb(0xFF, 0x6B, 0x6B), err);
                }
                ui.separator();
                let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(
                    row,
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    },
                );
            });
        if paste {
            self.paste_login_info();
        }
        if add_user {
            let (user_id, username, client_id, token) = (
                self.login.user_id.clone(),
                self.login.username.clone(),
                self.login.client_id.clone(),
                self.login.oauth_token.clone(),
            );
            match self.log_in_with_credentials(&user_id, &username, &client_id, &token) {
                Ok(()) => self.login = LoginDialog::default(),
                Err(err) => self.login.error = Some(err),
            }
        }
        if !open || close {
            self.login = LoginDialog::default();
        }
    }

    fn account_button(&mut self, ui: &mut egui::Ui) {
        match self.account.clone() {
            Some(account) => {
                ui.menu_button(&account.login, |ui| {
                    if ui.button("Add account...").clicked() {
                        self.login.open = true;
                    }
                    if ui.button("Log out").clicked() {
                        self.log_out();
                    }
                });
            }
            None => {
                if ui.button("Log in").clicked() {
                    self.login.open = true;
                }
            }
        }
    }

    fn open_channel(&mut self, name: &str) {
        let name = name.trim().trim_start_matches('#');
        if name.is_empty() || name.contains(char::is_whitespace) {
            return;
        }
        self.selected = self.state.open(name);
        let _ = self.client.join(name);
    }

    fn close_channel(&mut self, index: usize) {
        if let Some(channel) = self.state.close(index) {
            let _ = self.client.part(&channel.name);
        }
        self.selected = self
            .selected
            .min(self.state.channels.len().saturating_sub(1));
    }

    /// Ported from `TwitchChannel::sendMessage` and
    /// `TwitchIrcServer::onMessageSendRequested`. Our message shows up when
    /// Twitch delivers it on the read connection, with our real badges.
    fn send_input(&mut self) {
        let Some(channel) = self.state.channels.get_mut(self.selected) else {
            return;
        };
        let Some(login) = self.account.as_ref().map(|a| &a.login) else {
            if !self.input.trim().is_empty() {
                channel.push(Message::system(
                    "You need to log in to send messages. Use \"Log in\" at the top right.",
                ));
            }
            return;
        };
        let high_rate_limit = channel.has_high_rate_limit(login);
        let text = prepare_message(
            &self.input,
            &channel.last_sent_message,
            high_rate_limit,
            ALLOW_DUPLICATE_MESSAGES,
        );
        if text.is_empty() {
            return;
        }
        match self.limiter.check(high_rate_limit, Instant::now()) {
            Ok(()) => {}
            Err(SendRefused::Show(warning)) => {
                channel.push(Message::system(warning));
                return;
            }
            Err(SendRefused::Quiet) => return,
        }
        match self.client.send_message(&channel.name, &text) {
            Ok(()) => {
                channel.last_sent_message = text;
                self.input.clear();
            }
            Err(err) => channel.push(Message::system(&format!("Could not send: {err}"))),
        }
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let mut close = None;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.account_button(ui);
                ui.with_layout(
                    egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                    |ui| {
                        self.tabs(ui, &mut close);
                    },
                );
            });
        });
        if let Some(i) = close {
            self.close_channel(i);
        }
    }

    fn tabs(&mut self, ui: &mut egui::Ui, close: &mut Option<usize>) {
        {
            for (i, channel) in self.state.channels.iter().enumerate() {
                let tab = ui.selectable_label(i == self.selected, &channel.name);
                if tab.clicked() {
                    self.selected = i;
                }
                if tab.middle_clicked() {
                    *close = Some(i);
                }
                tab.context_menu(|ui| {
                    if ui.button("Close tab").clicked() {
                        *close = Some(i);
                    }
                });
            }

            let field = ui.add(
                egui::TextEdit::singleline(&mut self.new_channel)
                    .hint_text("+ add channel")
                    .desired_width(110.0),
            );
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let name = std::mem::take(&mut self.new_channel);
                self.open_channel(&name);
            }
        }
    }

    fn input_bar(&mut self, ui: &mut egui::Ui) {
        let Some(channel) = self.state.channels.get(self.selected) else {
            return;
        };
        let modes = room_modes(&channel.room_state);
        let hint = if self.account.is_some() {
            format!("Send message to #{}", channel.name)
        } else {
            "Read-only (not logged in)".to_owned()
        };
        ui.add_space(4.0);
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.input)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        );
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.send_input();
            field.request_focus();
        }
        ui.horizontal(|ui| {
            ui.small(&self.state.status);
            if !modes.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small(modes);
                });
            }
        });
    }
}

impl eframe::App for ChatterinoApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            if let ClientEvent::AuthFailed { .. } = &event {
                // The saved token stopped working (revoked or expired).
                self.login.open = true;
                self.login.error =
                    Some("Your saved login no longer works. Please log in again.".to_owned());
            }
            // TwitchChannel::roomIdChanged: load the channel's emotes.
            if let ClientEvent::Event(TwitchEvent::RoomState(room)) = &event
                && let Some(room_id) = &room.room_id
            {
                self.emotes.load_channel(&room.channel, room_id);
            }
            self.state.apply(&event);
        }
        self.images.poll();
        self.emotes.poll(&mut self.state);
        self.login_window();

        egui::Panel::top("tabs").show(ui, |ui| self.tab_bar(ui));
        egui::Panel::bottom("input").show(ui, |ui| self.input_bar(ui));
        egui::CentralPanel::default().show(ui, |ui| match self.state.channels.get(self.selected) {
            Some(channel) => self.chat_view.show(
                ui,
                channel,
                &mut self.images,
                &self.emotes.badges,
                self.emotes.badge_generation,
            ),
            None => {
                ui.centered_and_justified(|ui| {
                    ui.label("Type a channel name in \"+ add channel\" and press Enter.");
                });
            }
        });
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let saved = SavedTabs {
            channels: self.state.channels.iter().map(|c| c.name.clone()).collect(),
            selected: self.selected,
            account: self.account.as_ref().map(|a| a.login.clone()),
        };
        eframe::set_value(storage, TABS_KEY, &saved);
    }
}

/// Helix calls need the client ID the token was made for.
fn helix_auth(account: &Account) -> Option<HelixAuth> {
    (!account.client_id.is_empty()).then(|| HelixAuth {
        client_id: account.client_id.clone(),
        token: account.token.clone(),
    })
}

/// Connects a new client and forwards its events to the UI thread.
fn start_client(
    runtime: &Handle,
    ctx: &egui::Context,
    account: Option<&Account>,
) -> (TwitchClient, Receiver<ClientEvent>) {
    let credentials = match account {
        Some(a) => Credentials::OAuth {
            login: a.login.clone(),
            token: a.token.clone(),
        },
        None => Credentials::Anonymous,
    };
    let mut config = ClientConfig {
        credentials,
        ..ClientConfig::default()
    };
    if let Ok(url) = std::env::var("CHATTERINO_IRC_URL") {
        config.url = url;
    }
    let _guard = runtime.enter();
    let (client, mut events) = TwitchClient::connect(config);
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    runtime.spawn(async move {
        while let Some(event) = events.recv().await {
            if tx.send(event).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    (client, rx)
}

/// A short summary of active chat modes, e.g. "slow 30s · subs-only".
fn room_modes(state: &RoomState) -> String {
    let mut modes = Vec::new();
    if let Some(secs) = state.slow.filter(|s| *s > 0) {
        modes.push(format!("slow {secs}s"));
    }
    if state.subs_only == Some(true) {
        modes.push("subs-only".to_owned());
    }
    if state.emote_only == Some(true) {
        modes.push("emote-only".to_owned());
    }
    if state.r9k == Some(true) {
        modes.push("r9k".to_owned());
    }
    match state.followers_only {
        Some(0) => modes.push("followers-only".to_owned()),
        Some(mins) if mins > 0 => modes.push(format!("followers-only {mins}m")),
        _ => {}
    }
    modes.join(" · ")
}

/// The image cache under the app-data folder, reading the C++
/// Chatterino's cache too. Old files are deleted a minute after start, as
/// in `RunGui.cpp`.
fn disk_cache(runtime: &Handle) -> DiskCache {
    let dir = match Paths::new(None) {
        Ok(paths) => paths.cache_directory(""),
        Err(err) => {
            tracing::warn!(%err, "no app data folder; caching in the temp folder");
            std::env::temp_dir().join("chatterino-rust-cache")
        }
    };
    let _ = std::fs::create_dir_all(&dir);
    let cpp = Paths::cpp_root().map(|root| root.join("Cache"));
    let cache = DiskCache::new(dir, cpp);
    let old = cache.clone();
    runtime.spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let _ = tokio::task::spawn_blocking(move || old.remove_old()).await;
    });
    cache
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_room_modes() {
        let state = RoomState {
            slow: Some(30),
            subs_only: Some(true),
            followers_only: Some(-1),
            ..RoomState::default()
        };
        assert_eq!(room_modes(&state), "slow 30s · subs-only");
        assert_eq!(room_modes(&RoomState::default()), "");
    }
}
