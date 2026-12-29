//! Display-only bounds. These projections are never written back to model history.

use crate::session_rules::voice_transcripts::VOICE_TRANSCRIPT_METADATA_KEY;
use serde_json::Value;

pub const MAX_INLINE_IMAGE: usize = 262_144;
pub const MAX_MESSAGE_IMAGES: usize = 1_048_576;
pub const WITHHELD_IMAGE: &str =
    "[image preview withheld: display size limit; original preserved in session history]";
// A long single-line URI must not swallow a short word on the next line, and
// same-line spaces only join base64-length chunks.
const MAX_WRAPPED_LINE: usize = 128;
const MIN_INLINE_WRAP_TOKEN: usize = 32;
const PROMPT_METADATA_KEYS: [&str; 2] = ["withheld_prompt", "typed_ask"];
const PREFIX: &[u8] = b"data:image/";
const SUFFIX: &[u8] = b";base64,";

fn starts_with_ignore_case(bytes: &[u8], at: usize, needle: &[u8]) -> bool {
    bytes
        .get(at..at + needle.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(needle))
}

/// Next `data:image/<type>;base64,` header at or after `from`, as `(start, body_start)`.
fn find_header(text: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    (from..bytes.len()).find_map(|start| {
        if !starts_with_ignore_case(bytes, start, PREFIX) {
            return None;
        }
        let kind = start + PREFIX.len();
        let length: usize = text[kind..]
            .chars()
            .take_while(|&c| c.is_alphanumeric() || matches!(c, '_' | '.' | '+' | '-'))
            .map(char::len_utf8)
            .sum();
        let semi = kind + length;
        (length > 0 && starts_with_ignore_case(bytes, semi, SUFFIX))
            .then_some((start, semi + SUFFIX.len()))
    })
}

fn skip(bytes: &[u8], from: usize, keep: impl Fn(u8) -> bool) -> usize {
    from + bytes[from..].iter().take_while(|&&b| keep(b)).count()
}

fn base64_end(bytes: &[u8], from: usize) -> usize {
    skip(bytes, from, |b| {
        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
    })
}

fn space_end(bytes: &[u8], from: usize) -> usize {
    skip(bytes, from, |b| matches!(b, b' ' | b'\t'))
}

/// End of a single-line or MIME-wrapped base64 body at `start`.
fn scan_data_image_end(bytes: &[u8], start: usize) -> usize {
    let n = bytes.len();
    let newline = |i: usize| matches!(bytes[i], b'\r' | b'\n');
    let mut end = base64_end(bytes, start);
    let first_len = end - start;
    let mut wrapped = false;
    while end < n {
        let ws_end = space_end(bytes, end);
        if ws_end == n {
            break;
        }
        if newline(ws_end) {
            let pos = ws_end
                + if bytes[ws_end..].starts_with(b"\r\n") {
                    2
                } else {
                    1
                };
            let pos = space_end(bytes, pos);
            let chunk_end = base64_end(bytes, pos);
            if chunk_end == pos {
                break;
            }
            let next = space_end(bytes, chunk_end);
            if next < n && !newline(next) {
                break;
            }
            if !wrapped && first_len > MAX_WRAPPED_LINE && chunk_end - pos < MIN_INLINE_WRAP_TOKEN {
                break;
            }
            end = next;
        } else if ws_end > end {
            let chunk_end = base64_end(bytes, ws_end);
            if chunk_end - ws_end < MIN_INLINE_WRAP_TOKEN
                || (chunk_end < n && !matches!(bytes[chunk_end], b' ' | b'\t' | b'\r' | b'\n'))
            {
                break;
            }
            end = chunk_end;
        } else {
            break;
        }
        wrapped = true;
    }
    end
}

/// Withholds inline `data:image` URIs over the per-image cap or the message's remaining budget.
pub fn bounded_display_text(text: &str) -> String {
    let mut budget = MAX_MESSAGE_IMAGES;
    let mut out = String::new();
    let (mut cursor, mut from) = (0, 0);
    while let Some((start, body_start)) = find_header(text, from) {
        let end = scan_data_image_end(text.as_bytes(), body_start);
        if end == body_start {
            from = body_start;
            continue;
        }
        out.push_str(&text[cursor..start]);
        // Limits count characters; only the header can contain multi-byte ones.
        let size = text[start..end].chars().count();
        if size > MAX_INLINE_IMAGE || size > budget {
            out.push_str(WITHHELD_IMAGE);
        } else {
            budget -= size;
            out.push_str(&text[start..end]);
        }
        cursor = end;
        from = end;
    }
    out.push_str(&text[cursor..]);
    out
}

/// A copy of `metadata` with string prompt mirrors bounded and model-only speech removed.
pub fn bounded_display_metadata(metadata: &Value) -> Value {
    let Some(map) = metadata.as_object() else {
        return metadata.clone();
    };
    Value::Object(
        map.iter()
            .filter(|(key, _)| key.as_str() != VOICE_TRANSCRIPT_METADATA_KEY)
            .map(|(key, value)| {
                let value = match value.as_str() {
                    Some(text) if PROMPT_METADATA_KEYS.contains(&key.as_str()) => {
                        bounded_display_text(text).into()
                    }
                    _ => value.clone(),
                };
                (key.clone(), value)
            })
            .collect(),
    )
}
