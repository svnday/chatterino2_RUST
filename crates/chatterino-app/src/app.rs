use std::sync::mpsc::{Receiver, channel};

use chatterino_core::{ChatState, Message, color};
use chatterino_twitch::{
    ClientConfig, ClientEvent, Credentials, RoomState, TokenInfo, TwitchClient,
};
use eframe::egui;
use tokio::runtime::Handle;

use crate::accounts::{self, Account};
use crate::chat_view;

const TABS_KEY: &str = "tabs";

/// What we save between launches. The token itself is in the keychain.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct SavedTabs {
    channels: Vec<String>,
    selected: usize,
    account: Option<String>,
}

/// State of the login dialog.
#[derive(Default)]
struct LoginDialog {
    open: bool,
    token: String,
    error: Option<String>,
    focused: bool,
    pending: Option<Receiver<Result<TokenInfo, String>>>,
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
        self.account = account;
        self.state.connected = false;
        self.state.status = "Connecting...".to_owned();
        for channel in &self.state.channels {
            let _ = self.client.join(&channel.name);
        }
    }

    fn start_login(&mut self) {
        let token = chatterino_twitch::auth::clean_token(&self.login.token);
        if token.is_empty() {
            self.login.error = Some("Paste a token first.".to_owned());
            return;
        }
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        self.runtime.spawn(async move {
            let result = chatterino_twitch::validate_token(&token)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.login.error = None;
        self.login.pending = Some(rx);
    }

    fn poll_login(&mut self) {
        let Some(rx) = &self.login.pending else {
            return;
        };
        let Ok(result) = rx.try_recv() else {
            return;
        };
        self.login.pending = None;
        let info = match result {
            Ok(info) => info,
            Err(err) => {
                self.login.error = Some(err);
                return;
            }
        };
        if !info.can_chat() {
            self.login.error = Some(format!(
                "This token is missing the {} scope(s), so it can't chat.",
                info.missing_chat_scopes().join(" and ")
            ));
            return;
        }
        let account = Account {
            login: info.login,
            token: chatterino_twitch::auth::clean_token(&self.login.token),
        };
        if let Err(err) = accounts::save(&account) {
            self.login.error = Some(format!("Logged in, but could not save the token: {err}"));
        } else {
            self.login = LoginDialog::default();
        }
        self.switch_account(Some(account));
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
        let mut submit = false;
        let busy = self.login.pending.is_some();
        egui::Window::new("Log in to Twitch")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&self.ctx, |ui| {
                ui.set_max_width(320.0);
                ui.label(
                    "Paste a Twitch user access token with the chat:read and chat:edit scopes. \
                     It's checked with Twitch and stored in your system's credential manager.",
                );
                ui.add_space(6.0);
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.login.token)
                        .password(true)
                        .hint_text("oauth token")
                        .desired_width(f32::INFINITY),
                );
                // Focus the field when the dialog opens. The first frame of a
                // window is a sizing pass, so wait until focus actually sticks.
                if !self.login.focused {
                    if field.has_focus() {
                        self.login.focused = true;
                    } else {
                        field.request_focus();
                    }
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, egui::Button::new("Log in")).clicked() {
                        submit = true;
                    }
                    if busy {
                        ui.spinner();
                        ui.label("Checking token...");
                    }
                });
                if let Some(err) = &self.login.error {
                    ui.colored_label(egui::Color32::from_rgb(0xFF, 0x6B, 0x6B), err);
                }
            });
        if submit && !busy {
            self.start_login();
        }
        if !open {
            self.login = LoginDialog::default();
        }
    }

    fn account_button(&mut self, ui: &mut egui::Ui) {
        match self.account.clone() {
            Some(account) => {
                ui.menu_button(&account.login, |ui| {
                    if ui.button("Switch account...").clicked() {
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

    fn send_input(&mut self) {
        let text = self.input.trim().to_owned();
        let Some(channel) = self.state.channels.get_mut(self.selected) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(login) = self.account.as_ref().map(|a| &a.login) else {
            channel.push(Message::system(
                "You are not logged in. Use \"Log in\" at the top right to chat.",
            ));
            return;
        };
        match self.client.send_message(&channel.name, &text) {
            Ok(()) => {
                // Twitch doesn't echo our own messages back, so show it locally.
                let mut echo = Message::system(&text);
                echo.kind = chatterino_core::MessageKind::Chat;
                echo.sender_login = Some(login.clone());
                echo.display_name.clone_from(login);
                echo.name_color = color::readable_on_dark(color::default_for(login));
                channel.push(echo);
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
            self.state.apply(&event);
        }
        self.poll_login();
        self.login_window();

        egui::Panel::top("tabs").show(ui, |ui| self.tab_bar(ui));
        egui::Panel::bottom("input").show(ui, |ui| self.input_bar(ui));
        egui::CentralPanel::default().show(ui, |ui| match self.state.channels.get(self.selected) {
            Some(channel) => chat_view::show(ui, channel),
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
