//! EventSub notifications as chat lines: moderation actions
//! (`channel.moderate` v2) and the AutoMod notices for your own held
//! messages (`channel.chat.user_message_hold/update`).
//!
//! Ported from `providers/twitch/eventsub/MessageBuilder.cpp`
//! (`makeModerateMessage`, `makeUserMessageHeldMessage`,
//! `makeUserMessageUpdateMessage`), `MessageHandlers.cpp`
//! (`handleModerateMessage` for clear, timeout and ban),
//! `Connection.cpp` (`onChannelModerate`, `hideDeletionActions`) and the
//! subscriptions made in `TwitchChannel::refreshPubSub`.

use std::collections::BTreeMap;

use chatterino_helix::SubscriptionRequest;
use chrono::{DateTime, Local, Utc};
use serde_json::Value;

use crate::moderation::ModerationOptions;
use crate::{Channel, Message, format_duration};

/// The subscriptions `TwitchChannel::refreshPubSub` keeps for a channel.
/// Moderators get moderation actions; everyone else gets the AutoMod
/// notices for their own messages. Anonymous users get none.
pub fn channel_subscriptions(
    room_id: &str,
    user_id: &str,
    is_mod: bool,
) -> Vec<SubscriptionRequest> {
    if room_id.is_empty() || user_id.is_empty() {
        return Vec::new();
    }
    let make = |kind: &str, version: &str, user_key: &str| SubscriptionRequest {
        subscription_type: kind.to_owned(),
        subscription_version: version.to_owned(),
        owner_user_id: user_id.to_owned(),
        conditions: BTreeMap::from([
            ("broadcaster_user_id".to_owned(), room_id.to_owned()),
            (user_key.to_owned(), user_id.to_owned()),
        ]),
    };
    if is_mod {
        vec![make("channel.moderate", "2", "moderator_user_id")]
    } else {
        vec![
            make("channel.chat.user_message_hold", "1", "user_id"),
            make("channel.chat.user_message_update", "1", "user_id"),
        ]
    }
}

/// Builds a system line from parts the way `emplaceSystemTextAndUpdate`
/// does: each part is followed by a space unless glued to the next.
#[derive(Default)]
struct Line {
    text: String,
}

impl Line {
    fn word(&mut self, word: &str) -> &mut Self {
        if !self.text.is_empty() && !self.text.ends_with(' ') {
            self.text.push(' ');
        }
        self.text.push_str(word);
        self
    }

    /// Appends without a space before (punctuation after a name).
    fn glue(&mut self, word: &str) -> &mut Self {
        self.text.push_str(word);
        self
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// `appendUser`: the display name (`MentionElement`).
fn user(v: &Value, prefix: &str) -> String {
    let name = str_of(v, &format!("{prefix}name"));
    if name.is_empty() {
        str_of(v, &format!("{prefix}login")).to_owned()
    } else {
        name.to_owned()
    }
}

fn system(text: &str, time: DateTime<Local>) -> Message {
    let mut msg = Message::system(text);
    msg.time = time;
    msg
}

/// `MessageBuilder::makeClearChatMessage` with an actor.
pub fn clear_chat_message(actor: &str, count: u32, time: DateTime<Local>) -> Message {
    let mut text = format!("{actor} cleared the chat.");
    if count > 1 {
        text.push_str(&format!(" ({count} times)"));
    }
    let mut msg = system(&text, time);
    msg.clear_chat = true;
    msg.moderation_action = true;
    msg.pubsub = true;
    msg.count = count;
    msg.timeout_user = Some(actor.to_owned());
    msg
}

/// What a `channel.moderate` event does to the channel.
#[derive(Debug, Clone, PartialEq)]
pub enum ModerateOutcome {
    /// A plain line (`makeModerateMessage`).
    Message(Message),
    /// `addOrReplaceTimeout`: timeouts and bans.
    Timeout(Message),
    /// `addOrReplaceClearChat`.
    Clear(Message),
    /// Unknown action, or hidden by `hideDeletionActions`.
    Nothing,
}

/// `Connection::onChannelModerate`.
pub fn moderate(
    event: &Value,
    time: DateTime<Utc>,
    options: &ModerationOptions,
) -> ModerateOutcome {
    let time = time.with_timezone(&Local);
    let action = str_of(event, "action");
    let moderator = user(event, "moderator_user_");
    let source = event
        .get("source_broadcaster_user_login")
        .and_then(Value::as_str)
        .map(|_| user(event, "source_broadcaster_user_"));
    // The action's own object, e.g. `"ban": {...}`.
    let field = match action {
        "add_blocked_term"
        | "add_permitted_term"
        | "remove_blocked_term"
        | "remove_permitted_term" => "automod_terms",
        "approve_unban_request" | "deny_unban_request" => "unban_request",
        a => a,
    };
    let data = event.get(field).cloned().unwrap_or(Value::Null);
    let target = user(&data, "user_");
    let target_login = str_of(&data, "user_login").to_owned();
    let reason = str_of(&data, "reason");

    // handleModerateMessage: clear, timeouts and bans always show.
    match action {
        "clear" => {
            return ModerateOutcome::Clear(clear_chat_message(
                str_of(event, "moderator_user_login"),
                1,
                time,
            ));
        }
        "timeout" | "shared_chat_timeout" | "ban" | "shared_chat_ban" => {
            let mut line = Line::default();
            if action.ends_with("timeout") {
                let expires = DateTime::parse_from_rfc3339(str_of(&data, "expires_at"))
                    .map_or(time.with_timezone(&Utc), |t| t.with_timezone(&Utc));
                let secs = (expires - time.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.0;
                let secs = secs.round().max(0.0) as u64;
                line.word(&moderator)
                    .word("timed out")
                    .word(&target)
                    .word("for")
                    .word(&format_duration(secs));
            } else {
                line.word(&moderator).word("banned").word(&target);
            }
            if let Some(source) = &source {
                line.word("in").word(source);
            }
            if reason.is_empty() {
                line.glue(".");
            } else {
                line.glue(":").word(reason);
            }
            let mut msg = system(&line.text, time);
            msg.timeout = true;
            msg.moderation_action = true;
            msg.pubsub = true;
            msg.timeout_user = Some(target_login);
            return ModerateOutcome::Timeout(msg);
        }
        _ => {}
    }

    // FIXME in C++: the message should be hidden during layout instead.
    if !options.show_deletions {
        return ModerateOutcome::Nothing;
    }

    let mut line = Line::default();
    let mut moderation_action = false;
    let mut untimeout = false;
    let mode = |line: &mut Line, mode: &str, on: bool, duration: Option<String>| {
        line.word(&moderator)
            .word("turned")
            .word(if on { "on" } else { "off" })
            .word(mode)
            .word("mode.");
        if let Some(duration) = duration {
            line.word(&duration);
        }
    };
    match action {
        "vip" => {
            line.word(&moderator)
                .word("has added")
                .word(&target)
                .word("as a VIP of this channel.");
        }
        "unvip" => {
            line.word(&moderator)
                .word("has removed")
                .word(&target)
                .word("as a VIP of this channel.");
        }
        "warn" => {
            moderation_action = true;
            line.word(&moderator).word("has warned").word(&target);
            let mut reasons: Vec<&str> = Vec::new();
            if !reason.is_empty() {
                reasons.push(reason);
            }
            if let Some(rules) = data.get("chat_rules_cited").and_then(Value::as_array) {
                reasons.extend(
                    rules
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|r| !r.is_empty()),
                );
            }
            if reasons.is_empty() {
                line.glue(".");
            } else {
                line.glue(":").word(&reasons.join(", "));
            }
        }
        "unban" | "shared_chat_unban" | "untimeout" | "shared_chat_untimeout" => {
            moderation_action = true;
            untimeout = true;
            let verb = if action.contains("unban") {
                "unbanned"
            } else {
                "untimedout"
            };
            line.word(&moderator).word(verb).word(&target);
            if let Some(source) = &source {
                line.word("in").word(source);
            }
            line.glue(".");
        }
        "delete" | "shared_chat_delete" => {
            moderation_action = true;
            line.word(&moderator)
                .word("deleted message from")
                .word(&target);
            if let Some(source) = &source {
                line.word("in").word(source);
            }
            line.word("saying:");
            let body = str_of(&data, "message_body");
            let limit = options.deleted_message_length_limit;
            if limit > 0 && body.chars().count() > limit {
                line.word(&(body.chars().take(limit).collect::<String>() + "…"));
            } else {
                line.word(body);
            }
        }
        "followers" => {
            let minutes = data
                .get("follow_duration_minutes")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let duration = (minutes > 0).then(|| format!("({minutes} minutes)"));
            mode(&mut line, "followers-only", true, duration);
        }
        "followersoff" => mode(&mut line, "followers-only", false, None),
        "emoteonly" => mode(&mut line, "emote-only", true, None),
        "emoteonlyoff" => mode(&mut line, "emote-only", false, None),
        "slow" => {
            let secs = data
                .get("wait_time_seconds")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            mode(&mut line, "slow", true, Some(format!("({secs} seconds)")));
        }
        "slowoff" => mode(&mut line, "slow", false, None),
        "subscribers" => mode(&mut line, "subscribers-only", true, None),
        "subscribersoff" => mode(&mut line, "subscribers-only", false, None),
        "uniquechat" => mode(&mut line, "unique-chat", true, None),
        "uniquechatoff" => mode(&mut line, "unique-chat", false, None),
        "add_blocked_term"
        | "add_permitted_term"
        | "remove_blocked_term"
        | "remove_permitted_term" => {
            moderation_action = true;
            let terms: Vec<&str> = data
                .get("terms")
                .and_then(Value::as_array)
                .map(|t| t.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            line.word(&moderator)
                .word(if str_of(&data, "action") == "add" {
                    "added"
                } else {
                    "removed"
                })
                .word(&join_terms(&terms))
                .word("as");
            if terms.len() == 1 {
                line.word("a");
            }
            line.word(str_of(&data, "list"))
                .word(if terms.len() == 1 { "term" } else { "terms" })
                .word("on AutoMod.");
        }
        "mod" | "unmod" => {
            line.word(&moderator)
                .word(if action == "mod" {
                    "modded"
                } else {
                    "unmodded"
                })
                .word(&target)
                .glue(".");
        }
        "raid" => {
            line.word(&moderator)
                .word("initiated a raid to")
                .word(&target)
                .glue(".");
        }
        "unraid" => {
            line.word(&moderator)
                .word("canceled the raid to")
                .word(&target)
                .glue(".");
        }
        "approve_unban_request" | "deny_unban_request" => {
            moderation_action = true;
            let approved = data
                .get("is_approved")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            line.word(&moderator)
                .word(if approved { "approved" } else { "denied" })
                .word("the unban request from")
                .word(&target);
            let message = str_of(&data, "moderator_message");
            if message.is_empty() {
                line.glue(".");
            } else {
                line.glue(":").word(message);
            }
        }
        other => {
            tracing::warn!("Unhandled moderation action: {other}");
            return ModerateOutcome::Nothing;
        }
    }
    let mut msg = system(&line.text, time);
    msg.moderation_action = moderation_action;
    msg.untimeout = untimeout;
    msg.pubsub = untimeout;
    if !target_login.is_empty() && action != "raid" && action != "unraid" {
        msg.timeout_user = Some(target_login);
    }
    ModerateOutcome::Message(msg)
}

/// `"a"`, `"a" and "b"`, `"a", "b", and "c"`.
fn join_terms(terms: &[&str]) -> String {
    let mut out = String::new();
    for (i, term) in terms.iter().enumerate() {
        if i != 0 {
            if i == terms.len() - 1 {
                out.push_str(if terms.len() == 2 { " and " } else { ", and " });
            } else {
                out.push_str(", ");
            }
        }
        out.push('"');
        out.push_str(term);
        out.push('"');
    }
    out
}

/// `makeUserMessageHeldMessage` / `makeUserMessageUpdateMessage`.
pub fn user_message_notice(kind: &str, event: &Value, time: DateTime<Utc>) -> Option<Message> {
    let text = match kind {
        "channel.chat.user_message_hold" => {
            "Hey! Your message is being checked by mods and has not been sent."
        }
        "channel.chat.user_message_update" => match str_of(event, "status") {
            "approved" => "Mods have accepted your message.",
            "denied" => "Mods have denied your message.",
            _ => "Your message was lost in the void.",
        },
        _ => return None,
    };
    let mut msg = system(text, time.with_timezone(&Local));
    msg.kind = crate::MessageKind::Chat;
    msg.id = Some(format!("automod_{}", str_of(event, "message_id")));
    msg.sender_login = Some("automod".to_owned());
    msg.display_name = "AutoMod".to_owned();
    // QColor(0, 0, 255), shown as the name.
    msg.name_color = [0, 0, 255];
    msg.channel = str_of(event, "broadcaster_user_login").to_owned();
    Some(msg)
}

impl Channel {
    /// Applies an EventSub notification for this channel.
    pub fn apply_eventsub(
        &mut self,
        kind: &str,
        event: &Value,
        time: DateTime<Utc>,
        options: &ModerationOptions,
    ) {
        match kind {
            "channel.moderate" => match moderate(event, time, options) {
                ModerateOutcome::Message(msg) => self.push(msg),
                ModerateOutcome::Timeout(msg) => {
                    self.add_or_replace_timeout(msg, options.stack_style)
                }
                ModerateOutcome::Clear(msg) => {
                    self.add_or_replace_clear_chat(msg, options.stack_style)
                }
                ModerateOutcome::Nothing => {}
            },
            _ => {
                if let Some(msg) = user_message_notice(kind, event, time) {
                    self.push(msg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(action: &str, data: &str) -> Value {
        let field = match action {
            "add_blocked_term" | "remove_permitted_term" => "automod_terms",
            "approve_unban_request" | "deny_unban_request" => "unban_request",
            a => a,
        };
        serde_json::from_str(&format!(
            r#"{{"broadcaster_user_login":"pajlada","source_broadcaster_user_login":null,"moderator_user_id":"1","moderator_user_login":"modguy","moderator_user_name":"ModGuy","action":"{action}","{field}":{data}}}"#
        ))
        .unwrap()
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2025-02-01T12:01:02Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn text(action: &str, data: &str) -> String {
        match moderate(&event(action, data), now(), &ModerationOptions::default()) {
            ModerateOutcome::Message(m)
            | ModerateOutcome::Timeout(m)
            | ModerateOutcome::Clear(m) => m.text,
            ModerateOutcome::Nothing => String::new(),
        }
    }

    const USER: &str = r#""user_id":"7","user_login":"weeb123","user_name":"WEEB123""#;

    #[test]
    fn bans_and_timeouts() {
        assert_eq!(
            text("ban", &format!(r#"{{{USER},"reason":""}}"#)),
            "ModGuy banned WEEB123."
        );
        assert_eq!(
            text("ban", &format!(r#"{{{USER},"reason":"spam"}}"#)),
            "ModGuy banned WEEB123: spam"
        );
        assert_eq!(
            text(
                "timeout",
                &format!(r#"{{{USER},"reason":"","expires_at":"2025-02-01T12:11:02.4Z"}}"#)
            ),
            "ModGuy timed out WEEB123 for 10m."
        );
        assert_eq!(
            text("unban", &format!("{{{USER}}}")),
            "ModGuy unbanned WEEB123."
        );
        assert_eq!(
            text("untimeout", &format!("{{{USER}}}")),
            "ModGuy untimedout WEEB123."
        );
    }

    #[test]
    fn shared_chat() {
        let mut e = event("ban", &format!(r#"{{{USER},"reason":""}}"#));
        e["action"] = "shared_chat_ban".into();
        e["shared_chat_ban"] = e["ban"].clone();
        e["source_broadcaster_user_login"] = "forsen".into();
        e["source_broadcaster_user_name"] = "Forsen".into();
        let ModerateOutcome::Timeout(m) = moderate(&e, now(), &ModerationOptions::default()) else {
            panic!()
        };
        assert_eq!(m.text, "ModGuy banned WEEB123 in Forsen.");
    }

    #[test]
    fn modes() {
        assert_eq!(
            text("slow", r#"{"wait_time_seconds":30}"#),
            "ModGuy turned on slow mode. (30 seconds)"
        );
        assert_eq!(text("slowoff", "null"), "ModGuy turned off slow mode.");
        assert_eq!(
            text("followers", r#"{"follow_duration_minutes":10}"#),
            "ModGuy turned on followers-only mode. (10 minutes)"
        );
        assert_eq!(
            text("followers", r#"{"follow_duration_minutes":0}"#),
            "ModGuy turned on followers-only mode."
        );
        assert_eq!(
            text("emoteonly", "null"),
            "ModGuy turned on emote-only mode."
        );
        assert_eq!(
            text("subscribersoff", "null"),
            "ModGuy turned off subscribers-only mode."
        );
        assert_eq!(
            text("uniquechat", "null"),
            "ModGuy turned on unique-chat mode."
        );
    }

    #[test]
    fn other_actions() {
        assert_eq!(
            text("vip", &format!("{{{USER}}}")),
            "ModGuy has added WEEB123 as a VIP of this channel."
        );
        assert_eq!(
            text("unvip", &format!("{{{USER}}}")),
            "ModGuy has removed WEEB123 as a VIP of this channel."
        );
        assert_eq!(
            text("mod", &format!("{{{USER}}}")),
            "ModGuy modded WEEB123."
        );
        assert_eq!(
            text("unmod", &format!("{{{USER}}}")),
            "ModGuy unmodded WEEB123."
        );
        assert_eq!(
            text("raid", &format!(r#"{{{USER},"viewer_count":3}}"#)),
            "ModGuy initiated a raid to WEEB123."
        );
        assert_eq!(
            text("unraid", &format!("{{{USER}}}")),
            "ModGuy canceled the raid to WEEB123."
        );
        assert_eq!(
            text(
                "warn",
                &format!(r#"{{{USER},"reason":"be nice","chat_rules_cited":["Rule 1",""]}}"#)
            ),
            "ModGuy has warned WEEB123: be nice, Rule 1"
        );
        assert_eq!(
            text(
                "warn",
                &format!(r#"{{{USER},"reason":"","chat_rules_cited":null}}"#)
            ),
            "ModGuy has warned WEEB123."
        );
        assert_eq!(
            text(
                "delete",
                &format!(r#"{{{USER},"message_id":"m1","message_body":"hello there"}}"#)
            ),
            "ModGuy deleted message from WEEB123 saying: hello there"
        );
        assert_eq!(
            text(
                "approve_unban_request",
                &format!(r#"{{"is_approved":true,{USER},"moderator_message":""}}"#)
            ),
            "ModGuy approved the unban request from WEEB123."
        );
        assert_eq!(
            text(
                "deny_unban_request",
                &format!(r#"{{"is_approved":false,{USER},"moderator_message":"no"}}"#)
            ),
            "ModGuy denied the unban request from WEEB123: no"
        );
    }

    #[test]
    fn automod_terms() {
        assert_eq!(
            text(
                "add_blocked_term",
                r#"{"action":"add","list":"blocked","terms":["a"],"from_automod":false}"#
            ),
            "ModGuy added \"a\" as a blocked term on AutoMod."
        );
        assert_eq!(
            text(
                "remove_permitted_term",
                r#"{"action":"remove","list":"permitted","terms":["a","b","c"],"from_automod":false}"#
            ),
            "ModGuy removed \"a\", \"b\", and \"c\" as permitted terms on AutoMod."
        );
        assert_eq!(join_terms(&["a", "b"]), "\"a\" and \"b\"");
    }

    #[test]
    fn hide_deletion_actions_hides_lines_but_not_timeouts() {
        let options = ModerationOptions {
            show_deletions: false,
            ..ModerationOptions::default()
        };
        let vip = event("vip", &format!("{{{USER}}}"));
        assert_eq!(moderate(&vip, now(), &options), ModerateOutcome::Nothing);
        let ban = event("ban", &format!(r#"{{{USER},"reason":""}}"#));
        assert!(matches!(
            moderate(&ban, now(), &options),
            ModerateOutcome::Timeout(_)
        ));
    }

    #[test]
    fn eventsub_timeout_replaces_irc_timeout() {
        let mut channel = Channel::new("pajlada");
        let mut chat = Message::system("hi");
        chat.kind = crate::MessageKind::Chat;
        chat.sender_login = Some("weeb123".into());
        channel.push(chat);
        let irc = crate::moderation::timeout_message("weeb123", Some(600), Local::now());
        channel.add_or_replace_timeout(irc, Default::default());
        let mut e = event(
            "timeout",
            &format!(r#"{{{USER},"reason":"","expires_at":"2025-02-01T12:11:02Z"}}"#),
        );
        e["moderator_user_name"] = "ModGuy".into();
        channel.apply_eventsub(
            "channel.moderate",
            &e,
            Utc::now(),
            &ModerationOptions::default(),
        );
        let texts: Vec<_> = channel.messages.iter().map(|m| m.text.clone()).collect();
        assert_eq!(texts.len(), 2);
        assert!(
            texts[1].starts_with("ModGuy timed out WEEB123 for"),
            "{texts:?}"
        );
        assert!(channel.messages[0].disabled);
        // The IRC line arriving after the EventSub one is dropped.
        let irc = crate::moderation::timeout_message("weeb123", Some(600), Local::now());
        channel.add_or_replace_timeout(irc, Default::default());
        assert_eq!(channel.messages.len(), 2);
    }

    #[test]
    fn clear() {
        let mut channel = Channel::new("pajlada");
        let e = event("clear", "null");
        channel.apply_eventsub(
            "channel.moderate",
            &e,
            Utc::now(),
            &ModerationOptions::default(),
        );
        channel.apply_eventsub(
            "channel.moderate",
            &e,
            Utc::now(),
            &ModerationOptions::default(),
        );
        let texts: Vec<_> = channel.messages.iter().map(|m| m.text.clone()).collect();
        assert_eq!(texts, ["modguy cleared the chat. (2 times)"]);
    }

    #[test]
    fn held_message_notices() {
        let e: Value = serde_json::from_str(
            r#"{"broadcaster_user_login":"pajlada","message_id":"abc","status":"denied"}"#,
        )
        .unwrap();
        let held = user_message_notice("channel.chat.user_message_hold", &e, now()).unwrap();
        assert_eq!(
            held.text,
            "Hey! Your message is being checked by mods and has not been sent."
        );
        assert_eq!(held.display_name, "AutoMod");
        assert_eq!(held.id.as_deref(), Some("automod_abc"));
        let update = user_message_notice("channel.chat.user_message_update", &e, now()).unwrap();
        assert_eq!(update.text, "Mods have denied your message.");
    }

    #[test]
    fn subscriptions_follow_mod_status() {
        let mods = channel_subscriptions("11", "22", true);
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].subscription_type, "channel.moderate");
        assert_eq!(mods[0].conditions["moderator_user_id"], "22");
        let users = channel_subscriptions("11", "22", false);
        assert_eq!(users[0].subscription_type, "channel.chat.user_message_hold");
        assert_eq!(users[1].conditions["user_id"], "22");
        assert!(channel_subscriptions("11", "", true).is_empty());
    }
}
