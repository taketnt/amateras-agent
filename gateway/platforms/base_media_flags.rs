//! Preserve unknown flags on legacy attachments.
pub fn pad_inline_flags(media_urls: &[String], flags: &[Option<bool>]) -> Vec<Option<bool>> {
    pad_to(media_urls.len(), flags.to_vec())
}

fn pad_to(count: usize, mut padded: Vec<Option<bool>>) -> Vec<Option<bool>> {
    padded.resize(padded.len().max(count), None);
    padded
}

/// Preserve the distinction between a missing legacy list and an explicit false.
pub fn event_inline_flags(event: &serde_json::Value) -> Vec<Option<bool>> {
    let count = event["media_urls"].as_array().map_or(0, Vec::len);
    let flags: Vec<_> = event["media_text_inlined"]
        .as_array()
        .into_iter()
        .flatten()
        .map(serde_json::Value::as_bool)
        .collect();
    pad_to(count, flags)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_flags_are_unknown_and_never_shorten_an_existing_list() {
        let urls = vec![String::from("a"), String::from("b"), String::from("c")];
        let original = [Some(false), Some(true)];
        assert_eq!(
            pad_inline_flags(&urls, &original),
            [Some(false), Some(true), None]
        );
        assert_eq!(pad_inline_flags(&urls[..1], &original), original);
        assert_eq!(pad_inline_flags(&[], &original), original);
        assert!(pad_inline_flags(&[], &[]).is_empty());
    }

    #[test]
    fn omitted_null_and_mixed_lists_align_with_attachments() {
        for event in [
            json!({"media_urls":["a","b"]}),
            json!({"media_urls":["a","b"],"media_text_inlined":null}),
            json!({"media_urls":["a","b"],"media_text_inlined":[]}),
        ] {
            assert_eq!(event_inline_flags(&event), [None, None]);
        }
        let event = json!({"media_urls":["x"],"media_text_inlined":[null,false,true]});
        assert_eq!(event_inline_flags(&event), [None, Some(false), Some(true)]);
    }
}
