//! The input box's sent-message history, walked with Up and Down.
//!
//! Ported from `SplitInput.cpp`: `postMessageSend` and the
//! `previousMessage` / `nextMessage` hotkey actions (`prevMsg_`,
//! `prevIndex_`, `currMsg_`).

/// What a history step does to the input box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStep {
    /// Replace the input text with this, or `None` to leave it.
    pub text: Option<String>,
    /// Move the cursor to the end and close the completion popup.
    pub cursor_to_end: bool,
}

#[derive(Debug, Clone, Default)]
pub struct InputHistory {
    messages: Vec<String>,
    /// Which message is shown; `messages.len()` means the text being typed.
    index: usize,
    /// What was typed before going back in history.
    current: String,
}

impl InputHistory {
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    /// Records a sent message (`postMessageSend`). Repeats of the last
    /// message and blank messages aren't added.
    pub fn push(&mut self, message: &str) {
        if self.messages.last().is_none_or(|last| last != message) && !message.trim().is_empty() {
            self.messages.push(message.to_owned());
        }
        self.index = self.messages.len();
    }

    /// Forgets the draft when the input is cleared (`clearInput`).
    pub fn clear_draft(&mut self) {
        self.current.clear();
    }

    /// Up: shows the previous message, saving the draft first.
    pub fn previous(&mut self, input: &str) -> Option<HistoryStep> {
        if self.messages.is_empty() || self.index == 0 {
            return None;
        }
        if self.index == self.messages.len() {
            self.current = input.to_owned();
        }
        self.index -= 1;
        Some(HistoryStep {
            text: Some(self.messages[self.index].clone()),
            cursor_to_end: true,
        })
    }

    /// Down: shows the next message, or the draft after the newest one.
    pub fn next(&mut self, input: &str) -> Option<HistoryStep> {
        let len = self.messages.len();
        if len == 0 {
            return None;
        }
        if self.index != len - 1 && self.index != len {
            self.index += 1;
            return Some(HistoryStep {
                text: Some(self.messages[self.index].clone()),
                cursor_to_end: true,
            });
        }
        self.index = len;
        let came_from_history = input == self.messages[len - 1];
        let text = if came_from_history {
            // Back from the history: restore the draft.
            Some(self.current.clone())
        } else {
            if input != self.current {
                // Typing something new replaces the draft.
                self.current = input.to_owned();
            }
            None
        };
        Some(HistoryStep {
            text,
            cursor_to_end: came_from_history,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(step: Option<HistoryStep>) -> Option<String> {
        step.and_then(|s| s.text)
    }

    #[test]
    fn walks_history_and_restores_draft() {
        let mut h = InputHistory::default();
        h.push("one");
        h.push("two");
        h.push("two");
        h.push("  ");
        assert_eq!(h.messages(), ["one", "two"]);

        assert_eq!(text(h.previous("draft")), Some("two".into()));
        assert_eq!(text(h.previous("two")), Some("one".into()));
        assert_eq!(h.previous("one"), None);
        assert_eq!(text(h.next("one")), Some("two".into()));
        // Down from the newest message brings the draft back.
        assert_eq!(text(h.next("two")), Some("draft".into()));
        // Down again on the draft does nothing visible.
        let step = h.next("draft").unwrap();
        assert_eq!(step.text, None);
        assert!(!step.cursor_to_end);
    }

    #[test]
    fn down_on_new_text_keeps_it_as_draft() {
        let mut h = InputHistory::default();
        h.push("one");
        assert_eq!(h.next("typing").unwrap().text, None);
        assert_eq!(text(h.previous("typing")), Some("one".into()));
        assert_eq!(text(h.next("one")), Some("typing".into()));
    }

    #[test]
    fn empty_history_does_nothing() {
        let mut h = InputHistory::default();
        assert_eq!(h.previous("x"), None);
        assert_eq!(h.next("x"), None);
    }
}
