//! The Ignores page.
//!
//! Ported from `widgets/settingspages/IgnoresPage.cpp` and
//! `controllers/ignores/IgnoreModel.cpp`: a "Messages" tab with the ignored
//! phrases and a "Users" tab with the Twitch blocked-user options and the
//! current account's block list.

use chatterino_core::ignores::IgnorePhrase;
use chatterino_settings::{Settings, keys};
use eframe::egui;

use super::table::{Column, ColumnKind, EditableTable, Row, TableOptions};

/// `EditableModelView::addRegexHelpLink`.
pub const REGEX_HELP_URL: &str = "https://chatterino.com/help/regex";

const COLUMNS: [Column; 5] = [
    Column::new("Pattern", ColumnKind::Text, true),
    Column::new("Regex", ColumnKind::Check, false),
    Column::new("Case-sensitive", ColumnKind::Check, false),
    Column::new("Block", ColumnKind::Check, false),
    Column::new("Replacement", ColumnKind::Text, false),
];

/// `ShowBlockedUsersMessages` in combo-box order.
const SHOW_BLOCKED: [&str; 3] = ["Never", "If you are Moderator", "If you are Broadcaster"];

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum IgnoresTab {
    #[default]
    Messages,
    Users,
}

#[derive(Default)]
pub struct IgnoresPage {
    tab: IgnoresTab,
    table: EditableTable,
}

impl Row for IgnorePhrase {
    fn text(&self, column: usize) -> String {
        match column {
            0 => self.pattern.clone(),
            4 => self.replace_with.clone(),
            _ => String::new(),
        }
    }

    fn set_text(&mut self, column: usize, value: String) {
        match column {
            0 => self.pattern = value,
            4 => self.replace_with = value,
            _ => {}
        }
    }

    fn check(&self, column: usize) -> bool {
        match column {
            1 => self.regex,
            2 => self.case_sensitive,
            3 => self.is_block,
            _ => false,
        }
    }

    fn set_check(&mut self, column: usize, value: bool) {
        match column {
            1 => self.regex = value,
            2 => self.case_sensitive = value,
            3 => self.is_block = value,
            _ => {}
        }
    }
}

/// The phrase `addButtonPressed` appends.
fn new_phrase() -> IgnorePhrase {
    IgnorePhrase {
        pattern: "my pattern".to_owned(),
        regex: false,
        is_block: false,
        replace_with: IgnorePhrase::default().replace_with,
        case_sensitive: true,
    }
}

pub fn load(settings: &Settings) -> Vec<IgnorePhrase> {
    settings.get_serde(keys::IGNORED_MESSAGES)
}

/// A small tab bar (`QTabWidget`).
pub fn tab_bar<T: PartialEq + Copy>(ui: &mut egui::Ui, current: &mut T, tabs: &[(T, &str)]) {
    ui.horizontal(|ui| {
        for (tab, name) in tabs {
            ui.selectable_value(current, *tab, *name);
        }
    });
    ui.separator();
}

impl IgnoresPage {
    /// `blocked_users`: the current account's blocks (`IgnoresPage::onShow`),
    /// empty when anonymous.
    pub fn show(&mut self, ui: &mut egui::Ui, settings: &mut Settings, blocked_users: &[String]) {
        tab_bar(
            ui,
            &mut self.tab,
            &[
                (IgnoresTab::Messages, "Messages"),
                (IgnoresTab::Users, "Users"),
            ],
        );
        match self.tab {
            IgnoresTab::Messages => self.messages(ui, settings),
            IgnoresTab::Users => users(ui, settings, blocked_users),
        }
    }

    fn messages(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        ui.label("Ignore messages based certain patterns.");
        let mut rows = load(settings);
        let mut regex_link = |ui: &mut egui::Ui| {
            ui.hyperlink_to(
                egui::RichText::new("regex info").color(egui::Color32::from_rgb(0x99, 0x99, 0xff)),
                REGEX_HELP_URL,
            );
        };
        let response = self.table.show(
            ui,
            &mut rows,
            TableOptions {
                id: "ignored-phrases",
                columns: &COLUMNS,
                movable: true,
                show_header: true,
                search: ("", &[]),
                extra_buttons: Some(&mut regex_link),
            },
        );
        if response.add_pressed {
            rows.push(new_phrase());
        }
        if response.changed || response.add_pressed {
            settings.set_serde(keys::IGNORED_MESSAGES, &rows);
        }
    }
}

fn users(ui: &mut egui::Ui, settings: &mut Settings, blocked_users: &[String]) {
    ui.label(
        "/block <user> in chat blocks a user.\n/unblock <user> in chat unblocks a user.\n\
         You can also click on a user to open the usercard.",
    );
    let mut enabled = settings.get(&keys::ENABLE_TWITCH_BLOCKED_USERS);
    if ui
        .checkbox(&mut enabled, "Enable Twitch blocked users")
        .changed()
    {
        settings.set(&keys::ENABLE_TWITCH_BLOCKED_USERS, enabled);
    }
    ui.horizontal(|ui| {
        ui.label("Show messages from blocked users:");
        let current = settings.get(&keys::SHOW_BLOCKED_USERS_MESSAGES);
        let mut index = usize::try_from(current).unwrap_or(0);
        egui::ComboBox::from_id_salt("show-blocked-users")
            .selected_text(SHOW_BLOCKED.get(index).copied().unwrap_or_default())
            .show_ui(ui, |ui| {
                for (i, name) in SHOW_BLOCKED.iter().enumerate() {
                    ui.selectable_value(&mut index, i, *name);
                }
            });
        if i32::try_from(index).ok() != Some(current) {
            settings.set(
                &keys::SHOW_BLOCKED_USERS_MESSAGES,
                i32::try_from(index).unwrap_or(0),
            );
        }
    });
    ui.label("List of blocked users:");
    let mut sorted = blocked_users.to_vec();
    sorted.sort_by_key(|u| u.to_lowercase());
    egui::Frame::NONE
        .fill(egui::Color32::from_gray(0x1a))
        .inner_margin(4)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for user in &sorted {
                        ui.label(user);
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_round_trip_through_settings() {
        let mut settings = Settings::in_memory();
        assert!(load(&settings).is_empty());
        let mut p = new_phrase();
        p.set_check(3, true);
        p.set_text(4, "xD".to_owned());
        settings.set_serde(keys::IGNORED_MESSAGES, &vec![p.clone()]);
        let loaded = load(&settings);
        assert_eq!(loaded, vec![p]);
        assert_eq!(loaded[0].text(0), "my pattern");
        assert!(loaded[0].check(2), "new phrases are case-sensitive");
    }
}
