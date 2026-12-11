//! BetterTTV emotes. Ported from `providers/bttv/BttvEmotes.cpp`,
//! including the live update changes (`addEmote`, `updateEmote`).

use std::sync::Arc;

use serde::Deserialize;

use crate::{Emote, EmoteMap, FetchError, ImageSet, Provider, get_text};

pub const GLOBAL_EMOTES_URL: &str = "https://api.betterttv.net/3/cached/emotes/global";
pub const CHANNEL_EMOTES_URL: &str = "https://api.betterttv.net/3/cached/users/twitch/";

/// Global emotes drawn on top of the emote before them.
const ZERO_WIDTH_EMOTES: [&str; 8] = [
    "SoSnowy",
    "IceCold",
    "SantaHat",
    "TopHat",
    "ReinDeer",
    "CandyCane",
    "cvMask",
    "cvHazmat",
];

/// BTTV doesn't say how big an emote is, so assume 28x28 until it loads.
const EMOTE_BASE_SIZE: [f32; 2] = [28.0, 28.0];

#[derive(Deserialize)]
struct JsonEmote {
    id: String,
    code: String,
    #[serde(default)]
    user: Option<JsonUser>,
    #[serde(default)]
    channel: Option<String>,
}

#[derive(Deserialize)]
struct JsonUser {
    #[serde(rename = "displayName", default)]
    display_name: String,
}

#[derive(Deserialize)]
struct JsonChannel {
    #[serde(rename = "channelEmotes", default)]
    channel_emotes: Vec<JsonEmote>,
    #[serde(rename = "sharedEmotes", default)]
    shared_emotes: Vec<JsonEmote>,
}

fn images(id: &str) -> ImageSet {
    let url = |scale: &str| Some(format!("https://cdn.betterttv.net/emote/{id}/{scale}.webp"));
    ImageSet::from_urls([url("1x"), url("2x"), url("3x")], EMOTE_BASE_SIZE)
}

fn home_page(id: &str) -> Option<String> {
    Some(format!("https://betterttv.com/emotes/{id}"))
}

/// Parses `GET /3/cached/emotes/global`.
pub fn parse_global(json: &str) -> Result<EmoteMap, serde_json::Error> {
    let emotes: Vec<JsonEmote> = serde_json::from_str(json)?;
    Ok(emotes
        .into_iter()
        .map(|e| {
            let emote = Emote {
                tooltip: format!("{}\nGlobal BetterTTV Emote", e.code),
                images: images(&e.id),
                home_page: home_page(&e.id),
                zero_width: ZERO_WIDTH_EMOTES.contains(&e.code.as_str()),
                provider: Provider::Bttv,
                name: e.code.clone(),
                id: e.id,
            };
            (e.code, Arc::new(emote))
        })
        .collect())
}

/// `createChannelEmote` for one emote JSON object (also what the live
/// updates socket sends).
fn channel_emote(e: JsonEmote, channel_display_name: &str) -> Emote {
    let mut author = e.user.map(|u| u.display_name).unwrap_or_default();
    if author.is_empty() {
        author = e.channel.unwrap_or_default();
    }
    Emote {
        tooltip: channel_tooltip(&e.code, &author, channel_display_name),
        images: images(&e.id),
        home_page: home_page(&e.id),
        zero_width: false,
        provider: Provider::Bttv,
        name: e.code,
        id: e.id,
    }
}

/// An emote without an author was made by the broadcaster.
fn channel_tooltip(code: &str, author: &str, channel_display_name: &str) -> String {
    let (kind, by) = if author.is_empty() {
        ("Channel", channel_display_name)
    } else {
        ("Shared", author)
    };
    format!("{code}\n{kind} BetterTTV Emote\nBy: {by}")
}

/// `BttvEmotes::addEmote`: the emote in an `emote_create` event.
pub fn parse_live_emote(
    json: &serde_json::Value,
    channel_display_name: &str,
) -> Result<Emote, serde_json::Error> {
    Ok(channel_emote(
        JsonEmote::deserialize(json)?,
        channel_display_name,
    ))
}

/// `updateChannelEmote`: applies an `emote_update` event's `code` and
/// `user` to `old`. `None` when the event changes neither.
pub fn update_live_emote(
    old: &Emote,
    json: &serde_json::Value,
    channel_display_name: &str,
) -> Option<Emote> {
    let code = json.get("code").map(|c| c.as_str().unwrap_or_default());
    let user = json.get("user").map(|u| {
        u.get("displayName")
            .and_then(|d| d.as_str())
            .unwrap_or_default()
    });
    if code.is_none() && user.is_none() {
        return None;
    }
    let name = code.unwrap_or(&old.name).to_owned();
    // The author is only kept in the tooltip ("By: x", "Shared").
    let old_author = if old.tooltip.contains("\nShared BetterTTV Emote") {
        old.tooltip
            .lines()
            .last()
            .and_then(|l| l.strip_prefix("By: "))
            .unwrap_or_default()
    } else {
        ""
    };
    let author = user.unwrap_or(old_author);
    Some(Emote {
        tooltip: channel_tooltip(&name, author, channel_display_name),
        name,
        ..old.clone()
    })
}

/// Parses `GET /3/cached/users/twitch/{channel id}`.
pub fn parse_channel(
    json: &str,
    channel_display_name: &str,
) -> Result<EmoteMap, serde_json::Error> {
    let channel: JsonChannel = serde_json::from_str(json)?;
    let mut map = EmoteMap::new();
    for e in channel
        .channel_emotes
        .into_iter()
        .chain(channel.shared_emotes)
    {
        let emote = channel_emote(e, channel_display_name);
        map.insert(emote.name.clone(), Arc::new(emote));
    }
    Ok(map)
}

pub async fn fetch_global(client: &reqwest::Client) -> Result<EmoteMap, FetchError> {
    Ok(parse_global(
        &get_text(client, GLOBAL_EMOTES_URL, |r| r).await?,
    )?)
}

/// A channel's emotes. A channel without BTTV emotes is
/// [`FetchError::NotFound`].
pub async fn fetch_channel(
    client: &reqwest::Client,
    channel_id: &str,
    channel_display_name: &str,
) -> Result<EmoteMap, FetchError> {
    let url = format!("{CHANNEL_EMOTES_URL}{channel_id}");
    Ok(parse_channel(
        &get_text(client, &url, |r| r).await?,
        channel_display_name,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_global_emotes() {
        let map = parse_global(
            r#"[{"id":"54fa925e01e468494b85b54d","code":"OhMyGoodness","imageType":"png","animated":false,"userId":"5561169bd6b9d206222a8c19","modifier":false},
                {"id":"5849c9a4f52be01a7ee5f79d","code":"IceCold","imageType":"png","animated":false,"userId":"5561169bd6b9d206222a8c19","modifier":true}]"#,
        )
        .unwrap();
        let omg = &map["OhMyGoodness"];
        assert_eq!(
            omg.images.images[0].as_ref().unwrap().url,
            "https://cdn.betterttv.net/emote/54fa925e01e468494b85b54d/1x.webp"
        );
        assert!(!omg.zero_width);
        assert!(map["IceCold"].zero_width);
        assert_eq!(omg.tooltip, "OhMyGoodness\nGlobal BetterTTV Emote");
    }

    #[test]
    fn parses_channel_and_shared_emotes() {
        let map = parse_channel(
            r#"{"id":"x","bots":[],"avatar":"","channelEmotes":[{"id":"a","code":"ownEmote","imageType":"png","animated":false,"userId":"x"}],
                "sharedEmotes":[{"id":"b","code":"catJAM","imageType":"gif","animated":true,"user":{"id":"u","name":"someone","displayName":"Someone","providerId":"1"}}]}"#,
            "Pajlada",
        )
        .unwrap();
        assert_eq!(
            map["ownEmote"].tooltip,
            "ownEmote\nChannel BetterTTV Emote\nBy: Pajlada"
        );
        assert_eq!(
            map["catJAM"].tooltip,
            "catJAM\nShared BetterTTV Emote\nBy: Someone"
        );
    }

    #[test]
    fn live_update_emotes() {
        let json: serde_json::Value =
            serde_json::from_str(r#"{"id":"b1","code":"catJAM","user":{"displayName":"Someone"}}"#)
                .unwrap();
        let emote = parse_live_emote(&json, "Pajlada").unwrap();
        assert_eq!(emote.tooltip, "catJAM\nShared BetterTTV Emote\nBy: Someone");
        let renamed =
            update_live_emote(&emote, &serde_json::json!({"code": "catJAM2"}), "Pajlada").unwrap();
        assert_eq!(
            renamed.tooltip,
            "catJAM2\nShared BetterTTV Emote\nBy: Someone"
        );
        assert!(update_live_emote(&emote, &serde_json::json!({"id": "b1"}), "P").is_none());
        let own = parse_live_emote(&serde_json::json!({"id":"b2","code":"x"}), "Pajlada").unwrap();
        assert_eq!(own.tooltip, "x\nChannel BetterTTV Emote\nBy: Pajlada");
    }
}
