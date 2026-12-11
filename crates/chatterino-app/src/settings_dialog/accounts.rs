//! The Accounts page.
//!
//! Ported from `widgets/settingspages/AccountsPage.cpp` and
//! `controllers/accounts/AccountModel.cpp`: a list without header, a
//! "Twitch" category row above the accounts, Add opens the login dialog and
//! Remove drops the selected account (`TwitchAccountManager::removeUser`).

use chatterino_settings::Settings;
use eframe::egui;

use super::table::{Column, ColumnKind, EditableTable, Row, TableOptions};
use crate::accounts::{self, StoredAccount};

const COLUMNS: [Column; 1] = [Column::new("", ColumnKind::ReadOnly, true)];

enum AccountRow {
    Category(&'static str),
    Account(StoredAccount),
}

impl Row for AccountRow {
    fn text(&self, _column: usize) -> String {
        match self {
            AccountRow::Category(c) => (*c).to_owned(),
            AccountRow::Account(a) => a.username.clone(),
        }
    }

    fn is_heading(&self) -> bool {
        matches!(self, AccountRow::Category(_))
    }
}

fn rows(settings: &Settings) -> Vec<AccountRow> {
    let list = accounts::list(settings);
    let mut rows = Vec::new();
    if !list.is_empty() {
        rows.push(AccountRow::Category("Twitch"));
    }
    rows.extend(list.into_iter().map(AccountRow::Account));
    rows
}

/// Shows the page; returns true when Add was clicked (open the login
/// dialog).
pub fn show(ui: &mut egui::Ui, table: &mut EditableTable, settings: &mut Settings) -> bool {
    let mut rows = rows(settings);
    let before: Vec<StoredAccount> = rows
        .iter()
        .filter_map(|r| match r {
            AccountRow::Account(a) => Some(a.clone()),
            AccountRow::Category(_) => None,
        })
        .collect();
    // `setStyleSheet("background: #333")`
    let response = egui::Frame::NONE
        .fill(egui::Color32::from_gray(0x33))
        .show(ui, |ui| {
            table.show(
                ui,
                &mut rows,
                TableOptions {
                    id: "accounts",
                    columns: &COLUMNS,
                    movable: false,
                    show_header: false,
                    search: ("", &[]),
                    extra_buttons: None,
                },
            )
        })
        .inner;
    if response.changed {
        for account in &before {
            let still_there = rows
                .iter()
                .any(|r| matches!(r, AccountRow::Account(a) if a == account));
            if !still_there {
                accounts::remove(settings, account);
            }
        }
    }
    response.add_pressed
}
