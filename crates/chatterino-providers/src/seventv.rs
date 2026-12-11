//! 7TV emotes. Ported from `providers/seventv/SeventvEmotes.cpp` and
//! `SeventvAPI.cpp`. Live emote updates (the 7TV event API) come later.

use std::sync::Arc;

use serde::Deserialize;

use crate::{Emote, EmoteMap, FetchError, Image, ImageSet, Provider, get_text};

pub const GLOBAL_EMOTE_SET_URL: &str = "https://7tv.io/v3/emote-sets/global";
pub const USER_URL: &str = "https://7tv.io/v3/users/twitch/";

/// `SeventvActiveEmoteFlag::ZeroWidth`.
const ACTIVE_FLAG_ZERO_WIDTH: i64 = 1 << 0;
/// `SeventvEmoteFlag::ContentTwitchDisallowed`.
const EMOTE_FLAG_TWITCH_DISALLOWED: i64 = 1 << 24;

#[derive(Deserialize)]
struct ActiveEmote {
    id: String,
    name: String,
    #[serde(default)]
    flags: i64,
    #[serde(default)]
    data: Option<EmoteData>,
}

#[derive(Deserialize)]
struct EmoteData {
    #[serde(default)]
    name: String,
    #[serde(default)]
    flags: i64,
    #[serde(default)]
    listed: bool,
    #[serde(default)]
    owner: Option<Owner>,
    host: Host,
}

#[derive(Deserialize)]
struct Owner {
    #[serde(default)]
    display_name: String,
}

#[derive(Deserialize)]
struct Host {
    /// `//cdn.7tv.app/emote/{id}`
    url: String,
    #[serde(default)]
    files: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    #[serde(default)]
    width: f32,
    #[serde(default)]
    height: Option<f32>,
    format: String,
}

#[derive(Deserialize)]
struct EmoteSet {
    #[serde(default)]
    emotes: Vec<ActiveEmote>,
}

#[derive(Deserialize)]
struct User {
    #[serde(default)]
    emote_set: Option<EmoteSet>,
}

/// `SeventvEmotes::createImageSet`: the first four WEBP files, each scaled
/// against the first; the third slot prefers 4x and falls back to 3x.
fn image_set(host: &Host) -> Option<ImageSet> {
    let mut images: Vec<(Image, [f32; 2])> = Vec::new();
    let mut base_width = 0.0;
    for file in host.files.iter().filter(|f| f.format == "WEBP").take(4) {
        let scale = if base_width > 0.0 {
            base_width / file.width
        } else {
            base_width = file.width;
            1.0
        };
        images.push((
            Image {
                url: format!("https:{}/{}", host.url, file.name),
                scale,
            },
            [file.width, file.height.unwrap_or(16.0)],
        ));
    }
    let size = images.first()?.1;
    let mut it = images.into_iter().map(|(img, _)| img);
    let (x1, x2, x3, x4) = (it.next(), it.next(), it.next(), it.next());
    Some(ImageSet {
        images: [x1, x2, x4.or(x3)],
        size,
    })
}

fn parse_emotes(emotes: Vec<ActiveEmote>, is_global: bool) -> EmoteMap {
    let kind = if is_global { "Global" } else { "Channel" };
    let mut map = EmoteMap::new();
    for active in emotes {
        let Some(data) = active.data else { continue };
        // checkEmoteVisibility; showUnlistedSevenTVEmotes defaults to off.
        if !data.listed || data.flags & EMOTE_FLAG_TWITCH_DISALLOWED != 0 {
            continue;
        }
        let Some(images) = image_set(&data.host) else {
            tracing::debug!(emote = active.name, "7TV emote without images");
            continue;
        };
        let author = data
            .owner
            .map(|o| o.display_name)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "<deleted>".to_owned());
        let tooltip = if active.name == data.name {
            format!("{}\n{kind} 7TV Emote\nBy: {author}", active.name)
        } else {
            format!(
                "{}\nAlias of {}\n{kind} 7TV Emote\nBy: {author}",
                active.name, data.name
            )
        };
        let emote = Emote {
            images,
            tooltip,
            home_page: Some(format!("https://7tv.app/emotes/{}", active.id)),
            zero_width: active.flags & ACTIVE_FLAG_ZERO_WIDTH != 0,
            provider: Provider::SevenTv,
            id: active.id,
            name: active.name.clone(),
        };
        map.insert(active.name, Arc::new(emote));
    }
    map
}

/// Parses `GET /v3/emote-sets/global`.
pub fn parse_global(json: &str) -> Result<EmoteMap, serde_json::Error> {
    let set: EmoteSet = serde_json::from_str(json)?;
    Ok(parse_emotes(set.emotes, true))
}

/// Parses `GET /v3/users/twitch/{channel id}`.
pub fn parse_channel(json: &str) -> Result<EmoteMap, serde_json::Error> {
    let user: User = serde_json::from_str(json)?;
    Ok(user
        .emote_set
        .map(|set| parse_emotes(set.emotes, false))
        .unwrap_or_default())
}

pub async fn fetch_global(client: &reqwest::Client) -> Result<EmoteMap, FetchError> {
    Ok(parse_global(
        &get_text(client, GLOBAL_EMOTE_SET_URL, |r| r).await?,
    )?)
}

/// A channel's emotes. A channel without a 7TV account is
/// [`FetchError::NotFound`].
pub async fn fetch_channel(
    client: &reqwest::Client,
    channel_id: &str,
) -> Result<EmoteMap, FetchError> {
    let url = format!("{USER_URL}{channel_id}");
    Ok(parse_channel(&get_text(client, &url, |r| r).await?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> &'static str {
        r#"[{"name":"1x.avif","width":32,"height":32,"format":"AVIF"},
            {"name":"1x.webp","width":32,"height":32,"format":"WEBP"},
            {"name":"2x.webp","width":64,"height":64,"format":"WEBP"},
            {"name":"3x.webp","width":96,"height":96,"format":"WEBP"},
            {"name":"4x.webp","width":128,"height":128,"format":"WEBP"}]"#
    }

    #[test]
    fn parses_emote_sets() {
        let json = format!(
            r#"{{"id":"global","name":"Global","emotes":[
                {{"id":"e1","name":"RainTime","flags":1,"data":{{"name":"RainTime","flags":256,"listed":true,"owner":{{"display_name":"Anatole"}},"host":{{"url":"//cdn.7tv.app/emote/e1","files":{f}}}}}}},
                {{"id":"e2","name":"alias","flags":0,"data":{{"name":"Original","flags":0,"listed":true,"owner":null,"host":{{"url":"//cdn.7tv.app/emote/e2","files":{f}}}}}}},
                {{"id":"e3","name":"unlisted","flags":0,"data":{{"name":"unlisted","flags":0,"listed":false,"host":{{"url":"//x","files":{f}}}}}}},
                {{"id":"e4","name":"banned","flags":0,"data":{{"name":"banned","flags":16777216,"listed":true,"host":{{"url":"//x","files":{f}}}}}}}]}}"#,
            f = files()
        );
        let map = parse_global(&json).unwrap();
        assert_eq!(map.len(), 2, "{:?}", map.keys());

        let rain = &map["RainTime"];
        assert!(rain.zero_width);
        assert_eq!(rain.tooltip, "RainTime\nGlobal 7TV Emote\nBy: Anatole");
        let urls: Vec<_> = rain
            .images
            .images
            .iter()
            .flatten()
            .map(|i| (i.url.as_str(), i.scale))
            .collect();
        assert_eq!(
            urls,
            [
                ("https://cdn.7tv.app/emote/e1/1x.webp", 1.0),
                ("https://cdn.7tv.app/emote/e1/2x.webp", 0.5),
                ("https://cdn.7tv.app/emote/e1/4x.webp", 0.25),
            ]
        );
        assert_eq!(rain.images.size, [32.0, 32.0]);

        assert_eq!(
            map["alias"].tooltip,
            "alias\nAlias of Original\nGlobal 7TV Emote\nBy: <deleted>"
        );
    }

    #[test]
    fn parses_a_channel() {
        let json = format!(
            r#"{{"id":"1","platform":"TWITCH","emote_set":{{"id":"s","emotes":[{{"id":"e1","name":"wideSpeedLaugh3","flags":0,"data":{{"name":"wideSpeedLaugh3","flags":0,"listed":true,"owner":{{"display_name":"x"}},"host":{{"url":"//cdn.7tv.app/emote/e1","files":{f}}}}}}}]}}}}"#,
            f = files()
        );
        let map = parse_channel(&json).unwrap();
        assert!(map["wideSpeedLaugh3"].tooltip.contains("Channel 7TV Emote"));
        assert!(parse_channel(r#"{"id":"1"}"#).unwrap().is_empty());
    }
}
