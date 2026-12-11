use std::sync::mpsc::Receiver;

use chatterino_core::{ChatState, Message, color};
use chatterino_twitch::{ClientEvent, RoomState, TwitchClient};
use eframe::egui;

use crate::chat_view;

const TABS_KEY: &str = "tabs";

/// What we save between launches.
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct SavedTabs {
    channels: Vec<String>,
    selected: usize,
}

pub struct ChatterinoApp {
    client: TwitchClient,
    events: Receiver<ClientEvent>,
    /// Our login when signed in; `None` when reading anonymously.
    login: Option<String>,
    state: ChatState,
    selected: usize,
    new_channel: String,
    input: String,
}

impl ChatterinoApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        client: TwitchClient,
        events: Receiver<ClientEvent>,
        login: Option<String>,
        extra_channels: &[String],
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let saved: SavedTabs = cc
            .storage
            .and_then(|s| eframe::get_value(s, TABS_KEY))
            .unwrap_or_default();
        let mut app = Self {
            client,
            events,
            login,
            state: ChatState {
                status: "Connecting...".to_owned(),
                ..ChatState::default()
            },
            selected: 0,
            new_channel: String::new(),
            input: String::new(),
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
        let Some(login) = &self.login else {
            channel.push(Message::system(
                "You are not logged in. Set TWITCH_LOGIN and TWITCH_TOKEN and restart to chat.",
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
        ui.horizontal_wrapped(|ui| {
            for (i, channel) in self.state.channels.iter().enumerate() {
                let tab = ui.selectable_label(i == self.selected, &channel.name);
                if tab.clicked() {
                    self.selected = i;
                }
                if tab.middle_clicked() {
                    close = Some(i);
                }
                tab.context_menu(|ui| {
                    if ui.button("Close tab").clicked() {
                        close = Some(i);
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
        });
        if let Some(i) = close {
            self.close_channel(i);
        }
    }

    fn input_bar(&mut self, ui: &mut egui::Ui) {
        let Some(channel) = self.state.channels.get(self.selected) else {
            return;
        };
        let modes = room_modes(&channel.room_state);
        let hint = if self.login.is_some() {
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
            self.state.apply(&event);
        }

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
        };
        eframe::set_value(storage, TABS_KEY, &saved);
    }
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
