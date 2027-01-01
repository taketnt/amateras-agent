use super::{
    platforms::base_chunking::chunk_markdown_message,
    stream_consumer_fences::{ensure_closed_code_fences, open_code_fence_span},
};
use serde_json::Value;

pub fn visible_prefix(text: &str, cursor: &str) -> String {
    if cursor.is_empty() {
        return text.into();
    }
    if let Some(raw) = text.strip_suffix(cursor) {
        return raw.into();
    }
    if let Some((raw, _)) = text.rsplit_once(cursor) {
        if ensure_closed_code_fences(&format!("{raw}{cursor}")) == text {
            return ensure_closed_code_fences(raw);
        }
    }
    text.into()
}
/// A durable partial receipt is an exact boundary, including whitespace.
/// Unlike a cosmetic preview, its last word must not be repeated.
pub(super) fn confirmed_prefix<'a>(text: &str, raw: &'a Value) -> Option<&'a str> {
    raw["delivered_prefix"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && text.starts_with(*s))
}

pub fn continuation_text(final_text: &str, shown: &str) -> String {
    let prefix = shown.trim_start();
    let target = final_text.trim_start();
    if prefix.is_empty() || !target.starts_with(prefix) {
        return final_text.to_owned();
    }
    let cut = prefix.len();
    if cut == target.len() {
        return String::new();
    }
    if let Some((start, end)) = open_code_fence_span(target, cut) {
        let mut at = cut;
        if cut > end && !prefix.ends_with('\n') && !target[cut..].starts_with('\n') {
            at = prefix.rfind('\n').map_or(cut, |i| i + 1);
        }
        let tail = target[at.max(end)..].trim_start_matches('\n');
        if tail.replace("\x60\x60\x60", "").trim().is_empty() {
            return String::new();
        }
        return format!("{}\n{tail}", &target[start..end]);
    }
    let mut boundary = cut;
    if !target[cut..].starts_with(char::is_whitespace) && !prefix.ends_with(char::is_whitespace) {
        if let Some(pos) = prefix.rfind([' ', '\n']) {
            boundary = pos + 1;
        }
    }
    target[boundary..].trim_start().into()
}
pub fn split_text_chunks(text: &str, limit: usize, measure: &dyn Fn(&str) -> usize) -> Vec<String> {
    if text.is_empty() {
        return vec![];
    }
    chunk_markdown_message(text, limit, Some(measure))
}
pub fn is_flood_error(result: &Value) -> bool {
    let err = result["error"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    result["raw_response"]["permanent"] != true
        && (err.contains("flood")
            || err.contains("retry after")
            || err.contains("rate")
            || result["status"] == 429)
}
pub fn fallback_flood_retry_delay(result: &Value, max: f64) -> Option<f64> {
    if !is_flood_error(result) {
        return None;
    }
    let delay = result["retry_after"]
        .as_f64()
        .or_else(|| result["retry_after"].as_str()?.parse().ok())
        .filter(|s| s.is_finite() && *s != 0.)
        .unwrap_or(3.);
    (delay <= max).then_some(delay.max(0.))
}
pub fn send_failure_may_have_delivered(result: &Value) -> bool {
    if result["retryable"] == true {
        return false;
    }
    if let Some(uncertain) = result["raw_response"]["delivery_uncertain"].as_bool() {
        return uncertain;
    }
    let err = result["error"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    err.contains("timeout") || err.contains("timed out")
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        delivered_prefix,
        last_message_id,
        partial_overflow,
        permanent,
        skipped,
        unattempted_chunks,
    }
}

crate::native::inputs::required! {
    Raw {
        delivery_uncertain,
    }
    RawResponse {
        delivery_uncertain,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ErrLower {
        flood ["flood"],
        rate ["rate"],
    }
    Error {
        timeout ["timeout"],
    }
    Name {
        timeout ["timeout"],
    }
    Raw {
        delivery_uncertain ["delivery_uncertain"],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_reply_to ["reply_to"],
    }
}
