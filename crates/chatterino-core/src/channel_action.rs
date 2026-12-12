//! Parsing for the moderation commands that act on a user in one or more
//! channels (`/ban`, `/timeout`, `/unban`).
//!
//! Ported from `controllers/commands/common/ChannelAction.cpp`,
//! `util/Twitch.cpp` (`parseUserNameOrID`) and `util/Helpers.cpp`
//! (`parseDurationToSeconds`).

/// A user known by login, ID, or both (`IncompleteHelixUser`). Empty
/// strings mean unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncompleteUser {
    pub id: String,
    pub login: String,
    pub display_name: String,
}

impl IncompleteUser {
    /// Fills in the ID, login and display name from the first of `users`
    /// (`(id, login, display_name)`) that matches the login, or the ID when
    /// the login is unknown (`IncompleteHelixUser::hydrateFrom`). `false`
    /// when none matches.
    pub fn hydrate_from<'a>(
        &mut self,
        users: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    ) -> bool {
        let found = users.into_iter().find(|(id, login, _)| {
            if !self.login.is_empty() {
                login.to_lowercase() == self.login.to_lowercase()
            } else if !self.id.is_empty() {
                id.to_lowercase() == self.id.to_lowercase()
            } else {
                false
            }
        });
        match found {
            Some((id, login, display_name)) => {
                self.id = id.to_owned();
                self.login = login.to_owned();
                self.display_name = display_name.to_owned();
                true
            }
            None => false,
        }
    }
}

/// One action to perform (`PerformChannelAction`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelAction {
    pub channel: IncompleteUser,
    pub target: IncompleteUser,
    pub reason: String,
    /// Seconds, for timeouts; 0 otherwise.
    pub duration: i64,
}

/// `parseUserNameOrID`: `id:123` is an ID, anything else a login without a
/// leading `@`/`#` or trailing `,`. Returns `(login, id)`.
pub fn parse_user_name_or_id(input: &str) -> (String, String) {
    if let Some(id) = input.strip_prefix("id:") {
        return (String::new(), id.to_owned());
    }
    let name = input.strip_prefix(['@', '#']).unwrap_or(input);
    let name = name.strip_suffix(',').unwrap_or(name);
    (name.to_owned(), String::new())
}

/// `parseChannelAction`. `words` are the typed words, the command first.
/// `channel` is the channel it was typed in: `None` when there is none,
/// `Some(None)` when it is not a Twitch channel, otherwise its ID, login
/// and display name.
///
/// `--channel <channel>` (repeatable, before the target) overrides the
/// channel; anything after the first positional argument is positional,
/// like `QCommandLineParser::ParseAsPositionalArguments`.
pub fn parse_channel_action(
    words: &[String],
    channel: Option<Option<&IncompleteUser>>,
    command: &str,
    usage: &str,
    with_duration: bool,
    with_reason: bool,
) -> Result<Vec<ChannelAction>, String> {
    let Some(twitch_channel) = channel else {
        return Err(format!(
            "A {command} action must be performed with a channel as a context"
        ));
    };

    let (overrides, mut positional) = parse_options(words.get(1..).unwrap_or_default());
    if positional.is_empty() {
        return Err(format!("Missing target - {usage}"));
    }
    let (login, id) = parse_user_name_or_id(&positional.remove(0));
    let mut base = ChannelAction {
        target: IncompleteUser {
            id,
            login,
            display_name: String::new(),
        },
        ..Default::default()
    };

    if with_duration {
        if positional.is_empty() {
            base.duration = 10 * 60;
        } else {
            let duration = positional.remove(0);
            base.duration = parse_duration_to_seconds(&duration, 1);
            if base.duration <= 0 {
                return Err(format!("Invalid duration - {usage}"));
            }
            if with_reason {
                base.reason = positional.join(" ");
            }
        }
    } else if with_reason {
        base.reason = positional.join(" ");
    }

    if overrides.is_empty() {
        let Some(channel) = twitch_channel else {
            return Err(format!(
                "The {command} command only works in Twitch channels"
            ));
        };
        return Ok(vec![ChannelAction {
            channel: channel.clone(),
            ..base
        }]);
    }
    Ok(overrides
        .iter()
        .map(|c| {
            let (login, id) = parse_user_name_or_id(c);
            ChannelAction {
                channel: IncompleteUser {
                    id,
                    login,
                    display_name: String::new(),
                },
                ..base.clone()
            }
        })
        .collect())
}

/// Splits arguments into `--channel` values and positional arguments.
fn parse_options(args: &[String]) -> (Vec<String>, Vec<String>) {
    let mut channels = Vec::new();
    let mut positional = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if !positional.is_empty() {
            positional.push(arg.clone());
        } else if arg == "--" {
            positional.extend(iter.by_ref().cloned());
        } else if let Some(value) = arg.strip_prefix("--channel=") {
            channels.push(value.to_owned());
        } else if arg == "--channel" || arg == "-channel" {
            if let Some(value) = iter.next() {
                channels.push(value.clone());
            }
        } else if arg.starts_with('-') && arg.len() > 1 {
            // Unknown options are ignored.
        } else {
            positional.push(arg.clone());
        }
    }
    (channels, positional)
}

/// `parseDurationToSeconds`: `"1w 2h"`, `"5s3h4w"`, `"30m"` ... into
/// seconds; a bare number is multiplied by `no_unit_multiplier`. `-1` for
/// invalid input.
pub fn parse_duration_to_seconds(input: &str, no_unit_multiplier: u64) -> i64 {
    let input: Vec<char> = input.trim().chars().collect();
    if input.is_empty() {
        return -1;
    }
    let number = |from: usize, to: usize| -> u64 {
        input[from..to]
            .iter()
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    };

    let mut value: u64 = 0;
    let mut visiting_number = true;
    let mut number_start = 0;
    let mut pos = 0;
    while pos < input.len() {
        let c = input[pos];
        if visiting_number && !c.is_ascii_digit() {
            let parsed = number(number_start, pos);
            if c.is_whitespace() {
                while pos < input.len() && input[pos].is_whitespace() {
                    pos += 1;
                }
                if pos >= input.len() {
                    return -1;
                }
            }
            let Some(multiplier) = unit_multiplier(&input, &mut pos) else {
                return -1;
            };
            value = value.wrapping_add(parsed.wrapping_mul(multiplier));
            visiting_number = false;
        } else if !visiting_number && !c.is_whitespace() {
            if !c.is_ascii_digit() {
                return -1;
            }
            visiting_number = true;
            number_start = pos;
        }
        pos += 1;
    }
    if visiting_number {
        if number_start != 0 {
            return -1;
        }
        value = value.wrapping_add(number(0, input.len()).wrapping_mul(no_unit_multiplier));
    }
    value as i64
}

/// `findUnitMultiplierToSec`: reads the unit starting at `pos` and leaves
/// `pos` on its last character.
fn unit_multiplier(input: &[char], pos: &mut usize) -> Option<u64> {
    let start = *pos;
    let mut end = input.len();
    while *pos < input.len() {
        let c = input[*pos];
        if c.is_whitespace() || c.is_ascii_digit() {
            end = *pos;
            break;
        }
        *pos += 1;
    }
    if end == start {
        return None;
    }
    *pos = end - 1;
    let unit: String = input[start..end].iter().collect();
    let matches = |expected: &str| {
        unit.starts_with(expected)
            && (unit.len() == expected.len()
                || (unit.len() == expected.len() + 1 && unit.ends_with('s')))
    };
    let single = unit.chars().count() == 1;
    match unit.chars().next()? {
        's' if single || matches("second") => Some(1),
        'm' if single || matches("minute") => Some(60),
        'm' if unit == "mo" || matches("month") => Some(60 * 60 * 24 * 30),
        'h' if single || matches("hour") => Some(60 * 60),
        'd' if single || matches("day") => Some(60 * 60 * 24),
        'w' if single || matches("week") => Some(60 * 60 * 24 * 7),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The cases from the C++ test `Helpers.parseDurationToSeconds`.
    #[test]
    fn durations() {
        let cases: &[(&str, i64, u64)] = &[
            ("1 minutes 9s", 69, 1),
            ("22 m  17 s", 1337, 1),
            ("7d 5h 10m 52s", 623452, 1),
            ("2h 19m 5s  ", 8345, 1),
            ("3d 15 h 13m 54s", 314034, 1),
            ("27s", 27, 1),
            ("9h 36 m 29s", 34589, 7),
            ("1h 59s", 3659, 1),
            ("12d2h22m25s", 1045345, 1),
            ("2h22m25s12d", 1045345, 1),
            ("1d32s", 86432, 1),
            ("0", 0, 1),
            ("0 s", 0, 1),
            ("1weeks", 604800, 1),
            ("2 day5days", 604800, 1),
            ("1 day", 86400, 1),
            ("4 hours 30m 19h 30 minute", 86400, 1),
            ("3 months", 7776000, 1),
            ("1 mo 2month", 7776000, 1),
            ("1w 2h", 612000, 1),
            ("1w 1w 0s 4d", 1555200, 1),
            ("5s3h4w", 2430005, 1),
            ("30m", 1800, 1),
            ("1 week", 604800, 1),
            ("5 days 12 hours", 475200, 1),
            ("0", 0, 60),
            ("60", 3600, 60),
            ("1", 86400, 86400),
            ("1min", -1, 1),
            ("", -1, 1),
            ("1m5w+5", -1, 1),
            ("1h30", -1, 1),
            ("12 34w", -1, 1),
            ("4W", -1, 1),
            ("4Min", -1, 1),
            ("4sec", -1, 1),
        ];
        for &(input, expected, multiplier) in cases {
            assert_eq!(
                parse_duration_to_seconds(input, multiplier),
                expected,
                "{input:?}"
            );
        }
    }

    fn user(login: &str, id: &str) -> IncompleteUser {
        IncompleteUser {
            id: id.to_owned(),
            login: login.to_owned(),
            display_name: String::new(),
        }
    }

    fn forsen_channel() -> IncompleteUser {
        IncompleteUser {
            id: String::new(),
            login: "forsen".to_owned(),
            display_name: "forsen".to_owned(),
        }
    }

    fn action(channel: IncompleteUser, reason: &str, duration: i64) -> ChannelAction {
        ChannelAction {
            channel,
            target: user("forsen", ""),
            reason: reason.to_owned(),
            duration,
        }
    }

    fn parse(
        w: &[&str],
        context: bool,
        with_duration: bool,
        with_reason: bool,
    ) -> Result<Vec<ChannelAction>, String> {
        let channel = forsen_channel();
        let ctx = context.then_some(Some(&channel));
        let command = words(w)[0].clone();
        parse_channel_action(
            &words(w),
            ctx,
            &command,
            "usage string",
            with_duration,
            with_reason,
        )
    }

    /// The cases from the C++ test `Commands.parseBanActions`.
    #[test]
    fn ban_actions() {
        let ban = |w: &[&str], context| parse(w, context, false, true);
        assert_eq!(
            ban(
                &["/ban", "forsen", "the", "ban", "reason", "--channel", "xD"],
                true
            ),
            Ok(vec![action(
                forsen_channel(),
                "the ban reason --channel xD",
                0
            )])
        );
        assert_eq!(
            ban(&["/ban", "forsen", "the", "ban", "reason"], true),
            Ok(vec![action(forsen_channel(), "the ban reason", 0)])
        );
        assert_eq!(
            ban(&["/ban", "forsen"], true),
            Ok(vec![action(forsen_channel(), "", 0)])
        );
        assert_eq!(
            ban(&["/ban"], true),
            Err("Missing target - usage string".to_owned())
        );
        assert_eq!(
            ban(&["/ban"], false),
            Err("A /ban action must be performed with a channel as a context".to_owned())
        );
        assert_eq!(
            ban(&["/ban", "--channel", "pajlada"], true),
            Err("Missing target - usage string".to_owned())
        );
        assert_eq!(
            ban(&["/ban", "--channel", "pajlada", "forsen"], true),
            Ok(vec![action(user("pajlada", ""), "", 0)])
        );
        assert_eq!(
            ban(
                &[
                    "/ban",
                    "--channel",
                    "pajlada",
                    "--channel",
                    "id:11148817",
                    "forsen"
                ],
                true
            ),
            Ok(vec![
                action(user("pajlada", ""), "", 0),
                action(user("", "11148817"), "", 0)
            ])
        );
        assert_eq!(
            ban(
                &[
                    "/ban",
                    "--channel",
                    "pajlada",
                    "--channel",
                    "id:11148817",
                    "forsen",
                    "the",
                    "ban",
                    "reason"
                ],
                true
            ),
            Ok(vec![
                action(user("pajlada", ""), "the ban reason", 0),
                action(user("", "11148817"), "the ban reason", 0)
            ])
        );
    }

    /// The cases from the C++ test `Commands.parseTimeoutActions`.
    #[test]
    fn timeout_actions() {
        let timeout = |w: &[&str], context| parse(w, context, true, true);
        assert_eq!(
            timeout(&["/timeout", "forsen"], true),
            Ok(vec![action(forsen_channel(), "", 600)])
        );
        assert_eq!(
            timeout(&["/timeout", "forsen", "5m"], true),
            Ok(vec![action(forsen_channel(), "", 300)])
        );
        assert_eq!(
            timeout(
                &["/timeout", "forsen", "5m", "the", "timeout", "reason"],
                true
            ),
            Ok(vec![action(forsen_channel(), "the timeout reason", 300)])
        );
        assert_eq!(
            timeout(&["/timeout", "forsen", "the", "timeout", "reason"], true),
            Err("Invalid duration - usage string".to_owned())
        );
        assert_eq!(
            timeout(&["/timeout"], true),
            Err("Missing target - usage string".to_owned())
        );
        assert_eq!(
            timeout(&["/timeout"], false),
            Err("A /timeout action must be performed with a channel as a context".to_owned())
        );
        assert_eq!(
            timeout(&["/timeout", "--channel", "pajlada"], true),
            Err("Missing target - usage string".to_owned())
        );
        assert_eq!(
            timeout(&["/timeout", "--channel", "pajlada", "forsen"], true),
            Ok(vec![action(user("pajlada", ""), "", 600)])
        );
        assert_eq!(
            timeout(
                &[
                    "/timeout",
                    "--channel",
                    "pajlada",
                    "--channel",
                    "id:11148817",
                    "forsen",
                    "5m"
                ],
                true
            ),
            Ok(vec![
                action(user("pajlada", ""), "", 300),
                action(user("", "11148817"), "", 300)
            ])
        );
        assert_eq!(
            timeout(
                &[
                    "/timeout",
                    "--channel",
                    "pajlada",
                    "--channel",
                    "id:11148817",
                    "forsen",
                    "10m",
                    "the",
                    "timeout",
                    "reason"
                ],
                true
            ),
            Ok(vec![
                action(user("pajlada", ""), "the timeout reason", 600),
                action(user("", "11148817"), "the timeout reason", 600)
            ])
        );
    }

    /// The cases from the C++ test `Commands.parseUnbanActions`.
    #[test]
    fn unban_actions() {
        let unban = |w: &[&str], context| parse(w, context, false, false);
        assert_eq!(
            unban(&["/unban", "forsen"], true),
            Ok(vec![action(forsen_channel(), "", 0)])
        );
        assert_eq!(
            unban(&["/unban", "forsen", "foo", "bar", "baz"], true),
            Ok(vec![action(forsen_channel(), "", 0)])
        );
        assert_eq!(
            unban(&["/unban", "--channel", "pajlada", "forsen"], true),
            Ok(vec![action(user("pajlada", ""), "", 0)])
        );
    }

    #[test]
    fn non_twitch_channel_and_hydration() {
        assert_eq!(
            parse_channel_action(&words(&["/ban", "x"]), Some(None), "/ban", "u", false, true),
            Err("The /ban command only works in Twitch channels".to_owned())
        );
        let mut target = user("Forsen", "");
        assert!(target.hydrate_from([("1", "pajlada", "pajlada"), ("22", "forsen", "Forsen")]));
        assert_eq!(
            (target.id.as_str(), target.display_name.as_str()),
            ("22", "Forsen")
        );
        let mut by_id = user("", "1");
        assert!(by_id.hydrate_from([("1", "pajlada", "Pajlada")]));
        assert_eq!(by_id.login, "pajlada");
        assert!(!user("nobody", "").hydrate_from([("1", "pajlada", "pajlada")]));
    }
}
