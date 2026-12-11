//! IRCv3 message tags (`@key=value;key2=value2`).

use std::fmt;

/// The tags of a message, in the order they were received.
///
/// Values are stored unescaped. A tag without a value (`@flag`) is stored
/// with an empty string value, matching how Twitch treats it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tags(Vec<(String, String)>);

impl Tags {
    /// Parses the raw tag section, without its leading `@`.
    pub fn parse(raw: &str) -> Self {
        let tags = raw
            .split(';')
            .filter(|part| !part.is_empty())
            .map(|part| match part.split_once('=') {
                Some((key, value)) => (key.to_owned(), unescape(value)),
                None => (part.to_owned(), String::new()),
            })
            .collect();
        Self(tags)
    }

    /// The value of `key`. When a key repeats, the last value wins, as the
    /// IRCv3 spec requires.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Whether the tag is present at all.
    pub fn contains(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }

    /// Sets `key` to `value`, replacing an existing value.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        let value = value.into();
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

impl fmt::Display for Tags {
    /// Serializes the tags without the leading `@`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (key, value)) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(";")?;
            }
            f.write_str(key)?;
            if !value.is_empty() {
                write!(f, "={}", escape(value))?;
            }
        }
        Ok(())
    }
}

/// Unescapes a tag value per the IRCv3 message-tags spec.
pub(crate) fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(':') => out.push(';'),
            Some('s') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            // A trailing lone backslash is dropped.
            None => {}
        }
    }
    out
}

/// Escapes a tag value per the IRCv3 message-tags spec.
pub(crate) fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            ';' => out.push_str("\\:"),
            ' ' => out.push_str("\\s"),
            '\\' => out.push_str("\\\\"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescapes_values() {
        assert_eq!(unescape(r"a\sb\:c\\d\re\nf"), "a b;c\\d\re\nf");
        assert_eq!(unescape(r"\x"), "x");
        assert_eq!(unescape("trailing\\"), "trailing");
        assert_eq!(unescape(""), "");
    }

    #[test]
    fn escape_round_trips() {
        let value = "a b;c\\d\re\nf";
        assert_eq!(unescape(&escape(value)), value);
    }

    #[test]
    fn parses_flags_and_duplicates() {
        let tags = Tags::parse("flag;a=1;a=2;;b=");
        assert_eq!(tags.get("flag"), Some(""));
        assert_eq!(tags.get("a"), Some("2"));
        assert_eq!(tags.get("b"), Some(""));
        assert!(tags.contains("flag"));
        assert!(!tags.contains("c"));
    }

    #[test]
    fn insert_replaces() {
        let mut tags = Tags::default();
        tags.insert("reply-parent-msg-id", "abc");
        tags.insert("reply-parent-msg-id", "def");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags.to_string(), "reply-parent-msg-id=def");
    }
}
