//! The text box under a split's chat.
//!
//! Ported from `widgets/splits/SplitInput.cpp`, the completion parts of
//! `widgets/helper/ResizingTextEdit.cpp`,
//! `widgets/splits/InputCompletionPopup.cpp` and the default "Split input
//! box" hotkeys in `HotkeyController.cpp`:
//!
//! | Keys                              | Action                        |
//! | --------------------------------- | ----------------------------- |
//! | Enter, Shift+Enter                | send message                  |
//! | Ctrl+Enter, Ctrl+Shift+Enter      | send message and keep text    |
//! | Up / Down                         | previous / next sent message  |
//! | Tab / Shift+Tab                   | complete emote, user, command |
//! | Ctrl+E                            | open the emote picker         |
//!
//! While the `:emote` / `@user` popup is open, Up/Down pick a row,
//! Enter/Tab insert it and Escape closes it. Pasted newlines are kept while
//! editing and become spaces on send.

use chatterino_core::Channel;
use chatterino_core::completion::{
    self, CommandItem, CompletionKind, CompletionSettings, CompletionSources, PopupItem,
    TabCompletion,
};
use chatterino_core::input_history::InputHistory;
use eframe::egui::{self, Key, Modifiers, vec2};

use crate::emote_popup::EmotePopup;
use crate::images::ImageStore;

/// What the user asked the input box to do this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    /// Send the text; with `keep_input` the text stays in the box.
    Send { keep_input: bool },
}

/// What completion can draw from, for the split's channel.
pub struct CompletionInput<'a> {
    pub channel: &'a Channel,
    pub commands: &'a [CommandItem],
    pub settings: CompletionSettings,
    pub images: &'a mut ImageStore,
    /// `/emotes/favouriteEmotes`, for the emote picker.
    pub favourites: &'a mut Vec<String>,
}

/// The open `:emote` / `@user` popup.
struct Popup {
    kind: CompletionKind,
    items: Vec<PopupItem>,
    selected: usize,
}

#[derive(Default)]
pub struct SplitInput {
    pub text: String,
    history: InputHistory,
    /// A running Tab completion (`completionInProgress_`).
    tab: Option<TabCompletion>,
    popup: Option<Popup>,
    /// Text and cursor at the end of the last frame, to notice edits.
    last: Option<(String, usize)>,
    emote_popup: EmotePopup,
}

impl SplitInput {
    /// Draws the text box and handles its hotkeys.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        hint: &str,
        mut completion: Option<CompletionInput<'_>>,
    ) -> Option<InputAction> {
        let ctx = ui.ctx().clone();
        let focused = ctx.memory(|m| m.has_focus(id));
        let mut action = None;
        if focused {
            action = self.handle_keys(ui, id, completion.as_mut());
        } else {
            self.popup = None;
        }

        let mut open_picker = false;
        let response = ui
            .horizontal(|ui| {
                let response = ui.add(
                    egui::TextEdit::multiline(&mut self.text)
                        .id(id)
                        .hint_text(hint)
                        .desired_rows(1)
                        .desired_width(ui.available_width() - 28.0)
                        .lock_focus(true)
                        .return_key(None),
                );
                // The emote button (`ui_.emoteButton`).
                if ui
                    .add(egui::Button::new("☺").frame(false))
                    .on_hover_text("Emotes (Ctrl+E)")
                    .clicked()
                {
                    open_picker = true;
                }
                response
            })
            .inner;
        if open_picker {
            self.emote_popup.open();
        }

        // Typing or moving the cursor ends a Tab completion and updates the
        // popup (`onTextChanged`, `onCursorPositionChanged`).
        let cursor_now = cursor(&ctx, id).unwrap_or_else(|| self.text.chars().count());
        let now = (self.text.clone(), cursor_now);
        if self.last.as_ref() != Some(&now) {
            self.tab = None;
            self.last = Some(now);
            if let Some(c) = completion.as_ref() {
                self.update_popup(c);
            }
        }

        if focused && let (Some(c), Some(_)) = (completion.as_mut(), self.popup.as_ref()) {
            self.draw_popup(ui, id, response.rect, c);
        }

        if let Some(c) = completion.as_mut()
            && let Some(name) = self.emote_popup.show(
                &ctx,
                id.with("emote-popup"),
                c.channel,
                c.favourites,
                c.images,
            )
        {
            let at = cursor(&ctx, id).unwrap_or_else(|| self.text.chars().count());
            let (text, new_cursor) =
                chatterino_core::emote_popup::insert_emote(&self.text, at, &name);
            self.text = text;
            self.set_text_cursor(&ctx, id, new_cursor);
        }
        action
    }

    fn handle_keys(
        &mut self,
        ui: &mut egui::Ui,
        id: egui::Id,
        completion: Option<&mut CompletionInput<'_>>,
    ) -> Option<InputAction> {
        let ctx = ui.ctx().clone();
        let mut action = None;

        // The popup sees keys first (`InputCompletionPopup::eventFilter`).
        if let Some(popup) = self.popup.as_mut().filter(|p| !p.items.is_empty()) {
            let n = popup.items.len();
            let (up, down, accept, close) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(Modifiers::NONE, Key::Enter)
                        || i.consume_key(Modifiers::NONE, Key::Tab),
                    i.consume_key(Modifiers::NONE, Key::Escape),
                )
            });
            if up {
                popup.selected = (popup.selected + n - 1) % n;
            }
            if down {
                popup.selected = (popup.selected + 1) % n;
            }
            if close {
                self.popup = None;
            } else if accept {
                if let Some(c) = completion.as_deref() {
                    self.accept_popup(&ctx, id, c.settings);
                }
                return None;
            }
        }

        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::E)) {
            self.emote_popup.open();
        }

        // Tab / Shift+Tab without Ctrl (`ResizingTextEdit::keyPressEvent`).
        let (tab, backtab) = ui.input_mut(|i| {
            let backtab = i.consume_key(Modifiers::SHIFT, Key::Tab);
            (i.consume_key(Modifiers::NONE, Key::Tab), backtab)
        });
        if (tab || backtab)
            && let Some(c) = completion
        {
            self.tab_complete(&ctx, id, c, tab);
        }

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
        let step = if up {
            self.history.previous(&self.text)
        } else if down {
            self.history.next(&self.text)
        } else {
            None
        };
        if let Some(step) = step {
            if let Some(text) = step.text {
                self.text = text;
                self.tab = None;
            }
            if step.cursor_to_end {
                self.popup = None;
                self.set_text_cursor(&ctx, id, self.text.chars().count());
            }
        }
        action
    }

    fn tab_complete(
        &mut self,
        ctx: &egui::Context,
        id: egui::Id,
        c: &mut CompletionInput<'_>,
        forward: bool,
    ) {
        let cursor = cursor(ctx, id).unwrap_or_else(|| self.text.chars().count());
        match self.tab.as_mut() {
            Some(tab) => tab.step(forward),
            None => {
                let (query, _) = completion::text_under_cursor(&self.text, cursor);
                if query.chars().count() <= 1 {
                    return;
                }
                let sources = CompletionSources {
                    channel: c.channel,
                    commands: c.commands,
                    settings: c.settings,
                };
                let first = completion::is_first_word(&self.text, cursor, "");
                let completions = completion::tab_completions(&query, first, &sources);
                // An empty list still counts as a completion in progress.
                self.tab = Some(TabCompletion {
                    completions,
                    row: 0,
                });
            }
        }
        let Some(current) = self.tab.as_ref().and_then(|t| t.current()) else {
            return;
        };
        let (text, new_cursor) = completion::insert_tab_completion(&self.text, cursor, current);
        self.text = text;
        self.popup = None;
        self.set_text_cursor(ctx, id, new_cursor);
    }

    /// Inserts the selected popup row, then lets Tab keep cycling through
    /// the popup's rows (`SplitInput::showCompletionPopup`'s input action).
    fn accept_popup(&mut self, ctx: &egui::Context, id: egui::Id, settings: CompletionSettings) {
        let Some(popup) = self.popup.take() else {
            return;
        };
        let Some(item) = popup.items.get(popup.selected) else {
            return;
        };
        let cursor = cursor(ctx, id).unwrap_or_else(|| self.text.chars().count());
        let first = completion::is_first_word(&self.text, cursor, "");
        let continued = completion::popup_as_tab_completions(
            popup.kind,
            &popup.items,
            popup.selected,
            first,
            settings.mention_users_with_comma,
        );
        if let Some((text, new_cursor)) = completion::insert_popup_completion(
            &self.text,
            cursor,
            &item.insertion,
            first,
            settings.mention_users_with_comma,
        ) {
            self.text = text;
            self.set_text_cursor(ctx, id, new_cursor);
        }
        self.tab = continued.map(|(completions, row)| TabCompletion { completions, row });
    }

    /// `SplitInput::updateCompletionPopup`.
    fn update_popup(&mut self, c: &CompletionInput<'_>) {
        if self.tab.is_some() {
            self.popup = None;
            return;
        }
        let cursor = self.last.as_ref().map_or(0, |(_, c)| *c);
        let Some((kind, query)) = completion::popup_query(&self.text, cursor, &c.settings) else {
            self.popup = None;
            return;
        };
        let items = completion::popup_completions(kind, &query, c.channel, &c.settings);
        self.popup = Some(Popup {
            kind,
            items,
            selected: 0,
        });
    }

    fn draw_popup(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        input_rect: egui::Rect,
        c: &mut CompletionInput<'_>,
    ) {
        let Some(popup) = self.popup.as_mut() else {
            return;
        };
        if popup.items.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let time = ctx.input(|i| i.time);
        let width = input_rect.width().min(300.0);
        let row_height = 28.0;
        let height = (popup.items.len() as f32 * row_height).min(row_height * 8.0) + 8.0;
        // Centered above the input box, like the C++ popup.
        let pos = egui::pos2(
            input_rect.center().x - width / 2.0,
            input_rect.min.y - height - 4.0,
        );
        let mut clicked = None;
        egui::Area::new(id.with("completion-popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(&ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(width - 12.0);
                    egui::ScrollArea::vertical()
                        .max_height(height - 8.0)
                        .show(ui, |ui| {
                            for (i, item) in popup.items.iter().enumerate() {
                                let selected = i == popup.selected;
                                let response = ui
                                    .horizontal(|ui| {
                                        ui.set_min_height(row_height - 4.0);
                                        if let Some(emote) = &item.emote {
                                            let size = vec2(row_height - 6.0, row_height - 6.0);
                                            match emote
                                                .images
                                                .best_for(ppp)
                                                .and_then(|img| c.images.get(&img.url))
                                            {
                                                Some(img) => {
                                                    let aspect = img.size[0] as f32
                                                        / img.size[1].max(1) as f32;
                                                    let size = vec2(size.y * aspect, size.y);
                                                    ui.image((img.frame_at(time), size));
                                                }
                                                None => {
                                                    ui.allocate_space(size);
                                                }
                                            }
                                        }
                                        ui.selectable_label(selected, &item.text)
                                    })
                                    .inner;
                                if selected {
                                    response.scroll_to_me(None);
                                }
                                if response.clicked() {
                                    clicked = Some(i);
                                }
                            }
                        });
                });
            });
        if let Some(i) = clicked {
            popup.selected = i;
            self.accept_popup(&ctx, id, c.settings);
            ctx.memory_mut(|m| m.request_focus(id));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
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
        self.tab = None;
        self.popup = None;
    }

    /// Moves the cursor after changing the text ourselves, without that
    /// counting as an edit that ends the completion.
    fn set_text_cursor(&mut self, ctx: &egui::Context, id: egui::Id, char_index: usize) {
        set_cursor(ctx, id, char_index);
        self.last = Some((self.text.clone(), char_index));
    }
}

/// The text cursor of the text box `id`, as a character index.
fn cursor(ctx: &egui::Context, id: egui::Id) -> Option<usize> {
    egui::TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0)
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
