//! Import and export of the image uploader settings as ShareX-style JSON
//! (`.sxcu`), for the External tools page.
//!
//! Ported from `util/ImageUploader.cpp` (`imageuploader::detail`).

use fancy_regex::{Captures, Regex, RegexBuilder};
use serde_json::{Map, Value};

use crate::{Settings, keys};

/// `exportSettings`: the current settings as a JSON object.
pub fn export_settings(s: &Settings) -> Map<String, Value> {
    let mut obj = Map::new();
    let mut put = |k: &str, v: String| {
        obj.insert(k.to_owned(), Value::String(v));
    };
    put("Version", "1.0.0".to_owned());
    put("Name", "Chatterino Image Uploader Settings".to_owned());
    put("RequestMethod", "POST".to_owned());
    put("RequestURL", s.get(&keys::IMAGE_UPLOADER_URL));
    put("Body", "MultipartFormData".to_owned());
    put("FileFormName", s.get(&keys::IMAGE_UPLOADER_FORM_FIELD));
    put("URL", s.get(&keys::IMAGE_UPLOADER_LINK));
    put("DeletionURL", s.get(&keys::IMAGE_UPLOADER_DELETION_LINK));

    let headers = s.get(&keys::IMAGE_UPLOADER_HEADERS);
    let mut headers_obj = Map::new();
    for line in headers.split(';').filter(|l| !l.is_empty()) {
        let parts: Vec<&str> = line.split(':').filter(|p| !p.is_empty()).collect();
        if parts.len() >= 2 {
            headers_obj.insert(
                parts[0].trim().to_owned(),
                Value::String(parts[1..].join(":").trim().to_owned()),
            );
        }
    }
    if !headers_obj.is_empty() {
        obj.insert("Headers".to_owned(), Value::Object(sorted(headers_obj)));
    }
    sorted(obj)
}

/// `exportSettings` formatted like `QJsonDocument::toJson(Indented)`:
/// keys sorted, four-space indent.
pub fn export_json(s: &Settings) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut out, formatter);
    serde::Serialize::serialize(&Value::Object(export_settings(s)), &mut ser)
        .expect("a JSON value always serializes");
    out.push(b'\n');
    String::from_utf8(out).expect("serde_json writes UTF-8")
}

/// `QJsonObject` keeps its keys sorted.
fn sorted(map: Map<String, Value>) -> Map<String, Value> {
    let mut entries: Vec<_> = map.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.into_iter().collect()
}

/// `validateImportJson`: checks the clipboard text before importing.
pub fn validate_import_json(clipboard: &str) -> Result<Map<String, Value>, &'static str> {
    if clipboard.is_empty() {
        return Err("Clipboard must not be empty");
    }
    let doc: Value =
        serde_json::from_str(clipboard).map_err(|_| "Clipboard did not contain valid JSON")?;
    let Value::Object(obj) = doc else {
        return Err("JSON must be an object");
    };
    if !obj.contains_key("Version") {
        return Err("JSON must contain the 'Version' key");
    }
    if !obj.contains_key("RequestURL") {
        return Err("JSON must contain the 'RequestURL' key");
    }
    Ok(obj)
}

/// `importSettings`: writes the uploader settings and enables the uploader.
/// Returns false (and changes nothing) when a required key isn't a string.
pub fn import_settings(obj: &Map<String, Value>, s: &mut Settings) -> bool {
    let string = |k: &str| obj.get(k).and_then(Value::as_str);
    let (Some(url), Some(field), Some(link)) =
        (string("RequestURL"), string("FileFormName"), string("URL"))
    else {
        return false;
    };
    s.set(&keys::IMAGE_UPLOADER_URL, url.to_owned());
    s.set(&keys::IMAGE_UPLOADER_FORM_FIELD, field.to_owned());
    s.set(&keys::IMAGE_UPLOADER_LINK, parse_url(link));
    s.set(
        &keys::IMAGE_UPLOADER_DELETION_LINK,
        string("DeletionURL").map(parse_url).unwrap_or_default(),
    );
    let headers = match obj.get("Headers") {
        Some(Value::Object(h)) => sorted(h.clone())
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|v| format!("{k}: {v}")))
            .collect::<Vec<_>>()
            .join(";"),
        _ => String::new(),
    };
    s.set(&keys::IMAGE_UPLOADER_HEADERS, headers);
    s.set(&keys::IMAGE_UPLOADER_ENABLED, true);
    true
}

/// `parseUrl`: converts ShareX `{json:a.b[1]}` tokens to Chatterino's
/// `{a.b.1}`; `{response}` alone means no link.
fn parse_url(url: &str) -> String {
    if url.is_empty() || url.eq_ignore_ascii_case("{response}") {
        return String::new();
    }
    let token = RegexBuilder::new(r"\{json:([^{}]*(?:\{[^{}]*\}[^{}]*)*)\}*")
        .case_insensitive(true)
        .build()
        .expect("valid regex");
    let array = Regex::new(r"\[(\d+)\]").expect("valid regex");
    token
        .replace_all(url, |caps: &Captures<'_, str>| {
            let mut inner = caps.get(1).map_or("", |m| m.as_str()).trim();
            // `{json:input|jsonPath}`: only `{response}` input is supported.
            if let Some(pipe) = inner.rfind('|') {
                inner = inner[pipe + 1..].trim();
            }
            format!("{{{}}}", array.replace_all(inner, ".$1"))
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_url_like_cpp() {
        assert_eq!(
            parse_url("https://example.com/{json:foo.bar[1]}/{json:foo.bar[2]}"),
            "https://example.com/{foo.bar.1}/{foo.bar.2}"
        );
        assert_eq!(parse_url("{json:{response}|foo.bar[1]}"), "{foo.bar.1}");
        assert_eq!(parse_url("{RESPONSE}"), "");
        assert_eq!(parse_url("https://x/{link}"), "https://x/{link}");
    }

    #[test]
    fn import_and_export_round_trip() {
        assert_eq!(validate_import_json(""), Err("Clipboard must not be empty"));
        assert_eq!(
            validate_import_json("nope"),
            Err("Clipboard did not contain valid JSON")
        );
        assert_eq!(validate_import_json("[]"), Err("JSON must be an object"));
        assert_eq!(
            validate_import_json("{}"),
            Err("JSON must contain the 'Version' key")
        );
        let obj = validate_import_json(
            r#"{"Version":"15","RequestURL":"https://i.example/upload","FileFormName":"file",
                "URL":"{json:files[0].url}","Headers":{"b":"2","a":"x:y","n":3}}"#,
        )
        .unwrap();
        let mut s = Settings::in_memory();
        assert!(import_settings(&obj, &mut s));
        assert!(s.get(&keys::IMAGE_UPLOADER_ENABLED));
        assert_eq!(s.get(&keys::IMAGE_UPLOADER_LINK), "{files.0.url}");
        assert_eq!(s.get(&keys::IMAGE_UPLOADER_DELETION_LINK), "");
        assert_eq!(s.get(&keys::IMAGE_UPLOADER_HEADERS), "a: x:y;b: 2");

        let json = export_json(&s);
        assert!(json.starts_with("{\n    \"Body\": \"MultipartFormData\",\n"));
        let back = validate_import_json(&json).unwrap();
        assert_eq!(back["Headers"]["a"], "x:y");
        assert_eq!(back["RequestURL"], "https://i.example/upload");

        let missing = validate_import_json(r#"{"Version":1,"RequestURL":"u"}"#).unwrap();
        let mut untouched = Settings::in_memory();
        assert!(!import_settings(&missing, &mut untouched));
        assert!(!untouched.get(&keys::IMAGE_UPLOADER_ENABLED));
    }
}
