//! The chat model behind the Chatterino UI.
//!
//! This crate turns Twitch events into per-channel message history the UI
//! can draw. It does no networking and no drawing, so it is easy to test.

pub mod color;
pub mod layout;
pub mod live;
pub mod live_emotes;
mod message;
pub mod recent_messages;
pub mod send;
pub mod split_header;
pub mod words;

use std::collections::VecDeque;

use chatterino_twitch::{ClientEvent, RoomState, TwitchEvent};

pub use message::{Message, MessageKind, Rgb};
pub use words::{EmoteSets, Word};

/// The sequence number of a channel's first live message.
const FIRST_SEQ: u64 = 1 << 40;

/// How many messages a channel keeps. Chatterino's default.
pub const DEFAULT_MESSAGE_LIMIT: usize = 1000;

/// One joined channel and its message history.
#[derive(Debug, Clone)]
pub struct Channel {
    /// Channel login, lowercase, without `#`.
    pub name: String,
    pub messages: VecDeque<Message>,
    pub room_state: RoomState,
    /// Our own standing here, from `USERSTATE` badges.
    pub is_mod: bool,
    pub is_vip: bool,
    pub is_staff: bool,
    /// The last message we sent, to get around Twitch's duplicate check.
    pub last_sent_message: String,
    /// This channel's FFZ, BTTV and 7TV emotes.
    pub emotes: EmoteSets,
    /// Global emotes, shared by every channel.
    pub global_emotes: EmoteSets,
    /// Live status and display name, from Helix.
    pub live: live::LiveState,
    /// Recent-messages history bookkeeping.
    pub history: recent_messages::HistoryState,
    /// Numbers messages so views can cache their layout. Appended
    /// messages count up from `FIRST_SEQ`; history added at the start
    /// counts down from it, so the front always has the lowest number.
    next_seq: u64,
    prev_seq: u64,
    limit: usize,
}

impl Channel {
    pub fn new(name: &str) -> Self {
        Self::with_limit(name, DEFAULT_MESSAGE_LIMIT)
    }

    pub fn with_limit(name: &str, limit: usize) -> Self {
        let name = name.trim().trim_start_matches('#').to_lowercase();
        Self {
            room_state: RoomState {
                channel: name.clone(),
                ..RoomState::default()
            },
            name,
            messages: VecDeque::new(),
            is_mod: false,
            is_vip: false,
            is_staff: false,
            last_sent_message: String::new(),
            emotes: EmoteSets::default(),
            global_emotes: EmoteSets::default(),
            live: live::LiveState::default(),
            history: recent_messages::HistoryState::default(),
            next_seq: FIRST_SEQ,
            prev_seq: FIRST_SEQ,
            limit: limit.max(1),
        }
    }

    pub fn push(&mut self, mut message: Message) {
        message.seq = self.next_seq;
        self.next_seq += 1;
        if self.messages.len() == self.limit {
            self.messages.pop_front();
        }
        self.messages.push_back(message);
    }

    /// Whether `login` (the current user) gets the higher chat rate limit
    /// here: mods, VIPs and the broadcaster. (`TwitchChannel::hasHighRateLimit`.)
    pub fn has_high_rate_limit(&self, login: &str) -> bool {
        self.is_mod || self.is_vip || self.name.eq_ignore_ascii_case(login)
    }

    /// Applies a Twitch event addressed to this channel. Returns `false` if
    /// the event is for another channel or isn't shown.
    pub fn apply(&mut self, event: &TwitchEvent) -> bool {
        match event {
            TwitchEvent::Message(m) if m.channel == self.name => {
                let msg = Message::from_chat(m, &self.emotes, &self.global_emotes);
                self.push(msg);
            }
            TwitchEvent::UserNotice(n) if n.channel == self.name => {
                if !n.system_message.is_empty() {
                    self.push(Message::system(&n.system_message));
                }
                if let Some(m) = &n.message {
                    let mut msg = Message::from_chat(m, &self.emotes, &self.global_emotes);
                    msg.highlighted = true;
                    self.push(msg);
                }
            }
            TwitchEvent::Notice {
                channel: Some(c),
                text,
                ..
            } if *c == self.name => {
                self.push(Message::system(text));
            }
            TwitchEvent::UserState { channel, raw } if *channel == self.name => {
                // IrcMessageHandler::handleUserStateMessage
                if let Some(badges) = raw.tags.get("badges") {
                    let badges = chatterino_twitch::Badge::parse_list(badges);
                    let has = |name: &str| badges.iter().any(|b| b.name == name);
                    self.is_vip = has("vip");
                    self.is_staff = has("staff");
                    if has("moderator") || has("lead_moderator") {
                        self.is_mod = true;
                    } else if let Some(m) = raw.tags.get("mod") {
                        // Badges sometimes go missing; the mod tag doesn't.
                        self.is_mod = m == "1";
                    }
                } else if let Some(m) = raw.tags.get("mod") {
                    self.is_mod = m == "1";
                }
                return false;
            }
            TwitchEvent::RoomState(s) if s.channel == self.name => {
                merge_room_state(&mut self.room_state, s);
                return false;
            }
            TwitchEvent::ClearChat {
                channel,
                target_login,
                duration_secs,
                ..
            } if *channel == self.name => match target_login {
                Some(user) => {
                    for msg in self.messages.iter_mut() {
                        if msg.sender_login.as_deref() == Some(user.as_str()) {
                            msg.disabled = true;
                        }
                    }
                    let text = match duration_secs {
                        Some(secs) => {
                            format!("{user} has been timed out for {}.", format_duration(*secs))
                        }
                        None => format!("{user} has been permanently banned."),
                    };
                    self.push(Message::system(&text));
                }
                None => self.push(Message::system("Chat has been cleared by a moderator.")),
            },
            TwitchEvent::ClearMsg {
                channel,
                target_message_id,
                ..
            } if *channel == self.name => {
                if let Some(msg) = self
                    .messages
                    .iter_mut()
                    .find(|m| m.id.as_deref() == Some(target_message_id.as_str()))
                {
                    msg.disabled = true;
                    msg.deleted = true;
                }
            }
            _ => return false,
        }
        true
    }
}

fn merge_room_state(state: &mut RoomState, update: &RoomState) {
    if update.room_id.is_some() {
        state.room_id.clone_from(&update.room_id);
    }
    macro_rules! merge {
        ($($field:ident),*) => {$(
            if update.$field.is_some() {
                state.$field = update.$field;
            }
        )*};
    }
    merge!(emote_only, followers_only, r9k, slow, subs_only);
}

/// Formats a timeout length the way Chatterino does: `10m`, `1h 30m`, `7d`.
pub fn format_duration(secs: u64) -> String {
    const UNITS: [(u64, &str); 4] = [(86_400, "d"), (3_600, "h"), (60, "m"), (1, "s")];
    if secs == 0 {
        return "0s".into();
    }
    let mut rest = secs;
    let parts: Vec<String> = UNITS
        .iter()
        .filter_map(|&(size, unit)| {
            let n = rest / size;
            rest %= size;
            (n > 0).then(|| format!("{n}{unit}"))
        })
        .collect();
    parts.join(" ")
}

/// Every open channel, plus connection status, fed from client events.
#[derive(Debug, Default)]
pub struct ChatState {
    pub channels: Vec<Channel>,
    /// The connection status line, e.g. "Connected as justinfan123".
    pub status: String,
    pub connected: bool,
    pub global_emotes: EmoteSets,
}

impl ChatState {
    pub fn channel(&self, name: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.name == name)
    }

    /// Sets the global emotes for every channel, now and later.
    pub fn set_global_emotes(&mut self, emotes: EmoteSets) {
        for channel in &mut self.channels {
            channel.global_emotes = emotes.clone();
        }
        self.global_emotes = emotes;
    }

    pub fn channel_mut(&mut self, name: &str) -> Option<&mut Channel> {
        self.channels.iter_mut().find(|c| c.name == name)
    }

    /// Adds a channel if it isn't open yet. Returns its index.
    pub fn open(&mut self, name: &str) -> usize {
        let mut channel = Channel::new(name);
        channel.global_emotes = self.global_emotes.clone();
        if let Some(i) = self.channels.iter().position(|c| c.name == channel.name) {
            return i;
        }
        self.channels.push(channel);
        self.channels.len() - 1
    }

    pub fn close(&mut self, index: usize) -> Option<Channel> {
        (index < self.channels.len()).then(|| self.channels.remove(index))
    }

    /// Applies a client event to the matching channels.
    pub fn apply(&mut self, event: &ClientEvent) {
        match event {
            ClientEvent::Connected { login } => {
                self.connected = true;
                self.status = format!("Connected as {login}");
                // TwitchIrcServer::onReadConnected: "reconnected" replaces
                // a trailing "disconnected", otherwise add "connected".
                for channel in &mut self.channels {
                    match channel.messages.back_mut() {
                        Some(last) if last.disconnected_marker => {
                            *last = Message::system("reconnected");
                        }
                        _ => channel.push(Message::system("connected")),
                    }
                }
            }
            ClientEvent::Disconnected { reason, retry_in } => {
                // TwitchIrcServer::onDisconnected, once per outage.
                if self.connected {
                    for channel in &mut self.channels {
                        let mut msg = Message::system("disconnected");
                        msg.disconnected_marker = true;
                        channel.push(msg);
                    }
                }
                self.connected = false;
                self.status = format!(
                    "Disconnected ({reason}), retrying in {}s",
                    retry_in.as_secs().max(1)
                );
            }
            ClientEvent::AuthFailed { reason } => {
                self.connected = false;
                self.status = format!("Login failed: {reason}");
                for channel in &mut self.channels {
                    channel.push(Message::system(&format!("Login failed: {reason}")));
                }
            }
            ClientEvent::Event(event) => {
                for channel in &mut self.channels {
                    channel.apply(event);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chatterino_twitch::irc::IrcMessage;
    use std::time::Duration;

    fn event(line: &str) -> TwitchEvent {
        TwitchEvent::from_irc(IrcMessage::parse(line).unwrap())
    }

    #[test]
    fn keeps_only_the_last_messages() {
        let mut channel = Channel::with_limit("chan", 3);
        for i in 0..5 {
            channel.push(Message::system(&i.to_string()));
        }
        let texts: Vec<_> = channel.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["2", "3", "4"]);
    }

    #[test]
    fn routes_messages_to_their_channel() {
        let mut state = ChatState::default();
        state.open("#Forsen");
        state.open("pajlada");
        assert_eq!(state.open("forsen"), 0, "no duplicate tabs");
        state.apply(&ClientEvent::Event(event(":a!a@a PRIVMSG #pajlada :hi")));
        assert!(state.channel("forsen").unwrap().messages.is_empty());
        assert_eq!(state.channel("pajlada").unwrap().messages[0].text, "hi");
    }

    #[test]
    fn timeouts_grey_out_user_messages() {
        let mut channel = Channel::new("chan");
        channel.apply(&event("@id=1 :bad!bad@bad PRIVMSG #chan :spam"));
        channel.apply(&event("@id=2 :good!good@good PRIVMSG #chan :hello"));
        channel.apply(&event(
            "@ban-duration=600 :tmi.twitch.tv CLEARCHAT #chan :bad",
        ));
        assert!(channel.messages[0].disabled);
        assert!(!channel.messages[1].disabled);
        assert_eq!(channel.messages[2].text, "bad has been timed out for 10m.");

        channel.apply(&event(
            "@target-msg-id=2 :tmi.twitch.tv CLEARMSG #chan :hello",
        ));
        assert!(channel.messages[1].deleted);
    }

    #[test]
    fn merges_partial_room_state() {
        let mut channel = Channel::new("chan");
        channel.apply(&event(
            "@emote-only=0;slow=0;subs-only=0;room-id=5 :tmi.twitch.tv ROOMSTATE #chan",
        ));
        channel.apply(&event("@slow=30;room-id=5 :tmi.twitch.tv ROOMSTATE #chan"));
        assert_eq!(channel.room_state.slow, Some(30));
        assert_eq!(channel.room_state.emote_only, Some(false));
        assert!(channel.messages.is_empty());
    }

    #[test]
    fn user_notices_show_system_text_and_message() {
        let mut channel = Channel::new("chan");
        channel.apply(&event(
            "@msg-id=resub;system-msg=bob\\ssubscribed :tmi.twitch.tv USERNOTICE #chan :hype",
        ));
        assert_eq!(channel.messages[0].kind, MessageKind::System);
        assert_eq!(channel.messages[1].text, "hype");
        assert!(channel.messages[1].highlighted);
    }

    #[test]
    fn connection_events_update_status() {
        let mut state = ChatState::default();
        state.open("chan");
        state.apply(&ClientEvent::Connected { login: "me".into() });
        assert!(state.connected);
        state.apply(&ClientEvent::Disconnected {
            reason: "boom".into(),
            retry_in: Duration::from_secs(2),
        });
        assert!(!state.connected);
        assert!(state.status.contains("retrying in 2s"));
        let texts = |state: &ChatState| -> Vec<String> {
            state.channels[0]
                .messages
                .iter()
                .map(|m| m.text.clone())
                .collect()
        };
        assert_eq!(texts(&state), ["connected", "disconnected"]);
        state.apply(&ClientEvent::Connected { login: "me".into() });
        assert_eq!(texts(&state), ["connected", "reconnected"]);
    }

    #[test]
    fn user_state_sets_our_rate_limit() {
        let mut channel = Channel::new("chan");
        assert!(!channel.has_high_rate_limit("me"));
        assert!(channel.has_high_rate_limit("Chan"), "broadcaster");
        channel.apply(&event("@badges=vip/1 :tmi.twitch.tv USERSTATE #chan"));
        assert!(channel.is_vip && channel.has_high_rate_limit("me"));
        channel.apply(&event(
            "@badges=moderator/1;mod=1 :tmi.twitch.tv USERSTATE #chan",
        ));
        assert!(channel.is_mod && !channel.is_vip);
        channel.apply(&event("@badges=;mod=0 :tmi.twitch.tv USERSTATE #chan"));
        assert!(!channel.has_high_rate_limit("me"));
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(600), "10m");
        assert_eq!(format_duration(5_400), "1h 30m");
        assert_eq!(format_duration(1_209_600), "14d");
        assert_eq!(format_duration(61), "1m 1s");
    }
}
