//! Preserve attachment ordering and inline flags when a local cache lookup fails.
use super::media::RelayMediaClient;
use crate::gateway::platforms::{
    base_media_flags::pad_inline_flags, event::clean_attachment_filename,
};
use serde_json::{json, Value};
const MISSING: &str = "[The user sent an attachment (file) that could not be retrieved.]";

pub fn localize_inbound_media(
    event: &mut Value,
    client: Option<&RelayMediaClient>,
    mut cached: impl FnMut(&str, &str) -> Option<(String, String)>,
) -> usize {
    let Some(raw) = event["media_urls"].as_array() else {
        return 0;
    };
    if raw.is_empty() {
        return 0;
    }
    let urls: Vec<_> = raw
        .iter()
        .map(|s| s.as_str().unwrap_or("").to_owned())
        .collect();
    let flags: Vec<_> = event["media_text_inlined"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::as_bool)
        .collect();
    let padded = pad_inline_flags(&urls, &flags);
    let (mut paths, mut names, mut types, mut kept) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, url) in urls.iter().enumerate() {
        if url.is_empty() || url.contains(char::is_control) {
            continue;
        }
        let name = clean_attachment_filename(event["media_filenames"][i].as_str().unwrap_or(""));
        let (path, name) = if client.is_some_and(|c| c.is_relay_media_url(url)) {
            let Some((p, n)) = cached(url, &name) else {
                continue;
            };
            if p.is_empty() || p.contains(char::is_control) {
                continue;
            }
            (p, clean_attachment_filename(&n))
        } else if url.contains("/relay/media/") {
            continue;
        } else {
            (url.clone(), name)
        };
        paths.push(path);
        names.push(name);
        types.push(event["media_types"][i].as_str().unwrap_or("").to_owned());
        if !flags.is_empty() {
            kept.push(padded[i]);
        }
    }
    let missing = urls.len() - paths.len();
    event["media_urls"] = json!(paths);
    event["media_types"] = json!(types);
    event["media_filenames"] = json!(names);
    event["media_text_inlined"] = json!(kept);
    if missing > 0 {
        let mut text = event["text"].as_str().unwrap_or("").to_owned();
        for _ in 0..missing {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(MISSING);
        }
        event["text"] = json!(text);
    }
    missing
}

#[test]
fn missing_files_keep_parallel_flags_and_legacy_absence() {
    let client = RelayMediaClient::new("wss://relay.example/relay").unwrap();
    let mut event = json!({"text":"note","media_urls":["https://relay.example/relay/media/a","https://relay.example/relay/media/b","local"],"media_types":["a","b","c"],"media_filenames":["one","two","three"],"media_text_inlined":[true,false]});
    assert_eq!(
        localize_inbound_media(&mut event, Some(&client), |url, name| {
            url.ends_with("/b")
                .then(|| ("saved".into(), name.to_owned()))
        }),
        1
    );
    assert_eq!(event["media_urls"], json!(["saved", "local"]));
    assert_eq!(event["media_filenames"], json!(["two", "three"]));
    assert_eq!(event["media_types"], json!(["b", "c"]));
    assert_eq!(event["media_text_inlined"], json!([false, null]));
    assert_eq!(event["text"], format!("note\n{MISSING}"));
    let mut legacy = json!({"media_urls":["local","https://relay.example/relay/media/x"]});
    assert_eq!(
        localize_inbound_media(&mut legacy, None, |_, _| panic!()),
        1
    );
    assert_eq!(legacy["media_text_inlined"], json!([]));
    assert_eq!(legacy["media_urls"], json!(["local"]));
}
