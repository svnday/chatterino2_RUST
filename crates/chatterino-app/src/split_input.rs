//! The text box under a split's chat.
//!
//! Ported from `widgets/splits/SplitInput.cpp` and the default
//! "Split input box" hotkeys in `HotkeyController.cpp`:
//!
//! | Keys                              | Action                        |
//! | --------------------------------- | ----------------------------- |
//! | Enter, Shift+Enter                | send message                  |
//! | Ctrl+Enter, Ctrl+Shift+Enter      | send message and keep text    |
//! | Up / Down                         | previous / next sent message  |
//!
//! Pasted newlines are kept while editing and become spaces on send.

use chatterino_core::input_history::InputHistory;
use eframe::egui::{self, Key, Modifiers};

/// What the user asked the input box to do this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    /// Send the text; with `keep_input` the text stays in the box.
    Send { keep_input: bool },
}

#[derive(Default)]
pub struct SplitInput {
    pub text: String,
    history: InputHistory,
}

impl SplitInput {
    /// Draws the text box and handles its hotkeys.
    pub fn show(&mut self, ui: &mut egui::Ui, id: egui::Id, hint: &str) -> Option<InputAction> {
        let focused = ui.ctx().memory(|m| m.has_focus(id));
        let mut action = None;
        if focused {
            ui.input_mut(|i| {
                // Ctrl first: consume_key ignores extra Shift, not extra Ctrl.
                if i.consume_key(Modifiers::COMMAND, Key::Enter) {
                    action = Some(InputAction::Send { keep_input: true });
                } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                    action = Some(InputAction::Send { keep_input: false });
                }
            });
            let up = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
            let down = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
            if up {
                self.previous_message(ui.ctx(), id);
            } else if down {
                self.next_message(ui.ctx(), id);
            }
        }

        ui.add(
            egui::TextEdit::multiline(&mut self.text)
                .id(id)
                .hint_text(hint)
                .desired_rows(1)
                .desired_width(f32::INFINITY)
                .lock_focus(true)
                .return_key(None),
        );
        action
    }

    /// The text to send: newlines become spaces, like `handleSendMessage`.
    pub fn message(&self) -> String {
        self.text.replace('\n', " ")
    }

    /// `postMessageSend`: remembers the message and clears the box unless
    /// the text should be kept.
    pub fn post_message_send(&mut self, message: &str, keep_input: bool) {
        self.history.push(message);
        if !keep_input {
            self.clear();
        }
    }

    /// `clearInput`.
    pub fn clear(&mut self) {
        self.history.clear_draft();
        self.text.clear();
    }

    fn previous_message(&mut self, ctx: &egui::Context, id: egui::Id) {
        if let Some(step) = self.history.previous(&self.text) {
            self.apply(ctx, id, step.text, step.cursor_to_end);
        }
    }

    fn next_message(&mut self, ctx: &egui::Context, id: egui::Id) {
        if let Some(step) = self.history.next(&self.text) {
            self.apply(ctx, id, step.text, step.cursor_to_end);
        }
    }

    fn apply(&mut self, ctx: &egui::Context, id: egui::Id, text: Option<String>, to_end: bool) {
        if let Some(text) = text {
            self.text = text;
        }
        if to_end {
            set_cursor(ctx, id, self.text.chars().count());
        }
    }
}

/// Puts the text cursor of the text box `id` at a character index.
pub fn set_cursor(ctx: &egui::Context, id: egui::Id, char_index: usize) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let cursor = egui::text::CCursor::new(char_index);
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
    state.store(ctx, id);
}
