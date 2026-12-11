//! IRCv3 message parsing and serialization.
//!
//! This crate is protocol-only: it knows nothing about Twitch or networking.
//! It turns a raw IRC line such as
//!
//! ```text
//! @badges=moderator/1;color=#FF0000 :nick!nick@nick.tmi.twitch.tv PRIVMSG #chan :hello world
//! ```
//!
//! into an [`IrcMessage`] and back again.
//!
//! ```
//! use chatterino_irc::IrcMessage;
//!
//! let msg = IrcMessage::parse("@color=#FF0000 :nick!nick@host PRIVMSG #chan :hi there").unwrap();
//! assert_eq!(msg.command, "PRIVMSG");
//! assert_eq!(msg.tags.get("color"), Some("#FF0000"));
//! assert_eq!(msg.prefix.as_ref().unwrap().nick(), "nick");
//! assert_eq!(msg.params, ["#chan", "hi there"]);
//! ```

mod tags;

use std::fmt;

pub use tags::Tags;

/// An error produced while parsing a raw IRC line.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("message is empty")]
    Empty,
    #[error("message has tags but no command")]
    MissingCommand,
    #[error("prefix is empty")]
    EmptyPrefix,
}

/// The source of a message: either a server name or `nick!user@host`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefix {
    /// The nickname, or the server name when `user` and `host` are absent.
    pub name: String,
    pub user: Option<String>,
    pub host: Option<String>,
}

impl Prefix {
    /// Parses a prefix without its leading `:`.
    pub fn parse(raw: &str) -> Self {
        let (rest, host) = match raw.split_once('@') {
            Some((rest, host)) => (rest, Some(host.to_owned())),
            None => (raw, None),
        };
        let (name, user) = match rest.split_once('!') {
            Some((name, user)) => (name.to_owned(), Some(user.to_owned())),
            None => (rest.to_owned(), None),
        };
        Self { name, user, host }
    }

    /// The nickname (or server name) of the prefix.
    pub fn nick(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for Prefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        if let Some(user) = &self.user {
            write!(f, "!{user}")?;
        }
        if let Some(host) = &self.host {
            write!(f, "@{host}")?;
        }
        Ok(())
    }
}

/// A single IRC message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IrcMessage {
    pub tags: Tags,
    pub prefix: Option<Prefix>,
    /// The command, e.g. `PRIVMSG` or `001`. Kept exactly as received.
    pub command: String,
    /// All parameters, with the trailing parameter (if any) last.
    pub params: Vec<String>,
}

impl IrcMessage {
    /// Creates a message with a command and parameters and no tags or prefix.
    pub fn new<C, I, P>(command: C, params: I) -> Self
    where
        C: Into<String>,
        I: IntoIterator<Item = P>,
        P: Into<String>,
    {
        Self {
            tags: Tags::default(),
            prefix: None,
            command: command.into(),
            params: params.into_iter().map(Into::into).collect(),
        }
    }

    /// Parses one raw IRC line. A trailing `\r\n` is ignored.
    pub fn parse(line: &str) -> Result<Self, ParseError> {
        let mut rest = line.trim_end_matches(['\r', '\n']).trim_start_matches(' ');
        if rest.is_empty() {
            return Err(ParseError::Empty);
        }

        let mut tags = Tags::default();
        if let Some(stripped) = rest.strip_prefix('@') {
            let (raw_tags, after) = split_word(stripped);
            tags = Tags::parse(raw_tags);
            rest = after;
        }

        let mut prefix = None;
        if let Some(stripped) = rest.strip_prefix(':') {
            let (raw_prefix, after) = split_word(stripped);
            if raw_prefix.is_empty() {
                return Err(ParseError::EmptyPrefix);
            }
            prefix = Some(Prefix::parse(raw_prefix));
            rest = after;
        }

        let (command, mut rest) = split_word(rest);
        if command.is_empty() {
            return Err(ParseError::MissingCommand);
        }

        let mut params = Vec::new();
        while !rest.is_empty() {
            if let Some(trailing) = rest.strip_prefix(':') {
                params.push(trailing.to_owned());
                break;
            }
            let (param, after) = split_word(rest);
            params.push(param.to_owned());
            rest = after;
        }

        Ok(Self {
            tags,
            prefix,
            command: command.to_owned(),
            params,
        })
    }

    /// The parameter at `index`, if present.
    pub fn param(&self, index: usize) -> Option<&str> {
        self.params.get(index).map(String::as_str)
    }

    /// The last parameter, which for most commands is the message text.
    pub fn trailing(&self) -> Option<&str> {
        self.params.last().map(String::as_str)
    }
}

impl fmt::Display for IrcMessage {
    /// Serializes the message without the terminating `\r\n`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.tags.is_empty() {
            write!(f, "@{} ", self.tags)?;
        }
        if let Some(prefix) = &self.prefix {
            write!(f, ":{prefix} ")?;
        }
        f.write_str(&self.command)?;
        let count = self.params.len();
        for (i, param) in self.params.iter().enumerate() {
            let is_last = i + 1 == count;
            if is_last && (param.is_empty() || param.contains(' ') || param.starts_with(':')) {
                write!(f, " :{param}")?;
            } else {
                write!(f, " {param}")?;
            }
        }
        Ok(())
    }
}

impl std::str::FromStr for IrcMessage {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Splits off the next space-delimited word, skipping any extra spaces after it.
fn split_word(s: &str) -> (&str, &str) {
    match s.split_once(' ') {
        Some((word, rest)) => (word, rest.trim_start_matches(' ')),
        None => (s, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_twitch_privmsg() {
        let line = "@badge-info=;badges=moderator/1,partner/1;color=#5B99FF;display-name=StreamElements;emotes=;id=cfc93cb4-b4d3-41b5-9d7c-dc5e9a4e8b3e;mod=1;room-id=11148817;tmi-sent-ts=1594556065407;user-id=100135110 :streamelements!streamelements@streamelements.tmi.twitch.tv PRIVMSG #pajlada :hello there :)\r\n";
        let msg = IrcMessage::parse(line).unwrap();
        assert_eq!(msg.command, "PRIVMSG");
        assert_eq!(msg.tags.get("display-name"), Some("StreamElements"));
        assert_eq!(msg.tags.get("badge-info"), Some(""));
        assert_eq!(msg.tags.get("missing"), None);
        let prefix = msg.prefix.as_ref().unwrap();
        assert_eq!(prefix.nick(), "streamelements");
        assert_eq!(prefix.user.as_deref(), Some("streamelements"));
        assert_eq!(prefix.host.as_deref(), Some("streamelements.tmi.twitch.tv"));
        assert_eq!(msg.params, ["#pajlada", "hello there :)"]);
    }

    #[test]
    fn parses_ping_without_prefix() {
        let msg = IrcMessage::parse("PING :tmi.twitch.tv").unwrap();
        assert_eq!(msg.command, "PING");
        assert!(msg.prefix.is_none());
        assert_eq!(msg.params, ["tmi.twitch.tv"]);
    }

    #[test]
    fn parses_server_prefix_and_middle_params() {
        let msg = IrcMessage::parse(":tmi.twitch.tv 001 justinfan123 :Welcome, GLHF!").unwrap();
        let prefix = msg.prefix.unwrap();
        assert_eq!(prefix.name, "tmi.twitch.tv");
        assert!(prefix.user.is_none() && prefix.host.is_none());
        assert_eq!(msg.command, "001");
        assert_eq!(msg.params, ["justinfan123", "Welcome, GLHF!"]);
    }

    #[test]
    fn tolerates_extra_spaces() {
        let msg = IrcMessage::parse("  :a!b@c   JOIN    #chan  ").unwrap();
        assert_eq!(msg.command, "JOIN");
        assert_eq!(msg.params, ["#chan"]);
    }

    #[test]
    fn empty_trailing_param() {
        let msg = IrcMessage::parse("PRIVMSG #chan :").unwrap();
        assert_eq!(msg.params, ["#chan", ""]);
        assert_eq!(msg.to_string(), "PRIVMSG #chan :");
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(IrcMessage::parse(""), Err(ParseError::Empty));
        assert_eq!(IrcMessage::parse("\r\n"), Err(ParseError::Empty));
        assert_eq!(IrcMessage::parse("@a=b"), Err(ParseError::MissingCommand));
        assert_eq!(IrcMessage::parse(": PING"), Err(ParseError::EmptyPrefix));
    }

    #[test]
    fn round_trips() {
        // Canonical lines serialize back byte-for-byte.
        for line in [
            "PING tmi.twitch.tv",
            "JOIN #pajlada",
            "@msg-id=sub;system-msg=a\\sb\\:c :tmi.twitch.tv USERNOTICE #chan :hi there",
            ":nick!user@host PRIVMSG #chan ::)",
            "CAP REQ :twitch.tv/tags twitch.tv/commands",
        ] {
            let msg = IrcMessage::parse(line).unwrap();
            assert_eq!(msg.to_string(), line, "round trip of {line:?}");
            assert_eq!(IrcMessage::parse(&msg.to_string()).unwrap(), msg);
        }
        // A needless `:` on the last param is dropped but means the same thing.
        let msg = IrcMessage::parse("PING :tmi.twitch.tv").unwrap();
        assert_eq!(msg.to_string(), "PING tmi.twitch.tv");
    }

    #[test]
    fn builds_outgoing_messages() {
        let msg = IrcMessage::new("PRIVMSG", ["#chan", "hello world"]);
        assert_eq!(msg.to_string(), "PRIVMSG #chan :hello world");
        let msg = IrcMessage::new("NICK", ["justinfan1"]);
        assert_eq!(msg.to_string(), "NICK justinfan1");
    }
}
