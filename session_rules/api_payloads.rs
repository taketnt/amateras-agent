//! Retention of terminal API payloads and their response history.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const RETAINED: &str = "hermes-retained:";

pub(crate) fn decode_base64(encoded: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(encoded.len() / 4 * 3);
    let mut carry = 0u16;
    let mut bits = 0;
    let mut pad = 0;
    for b in encoded.bytes() {
        if b == b'=' {
            if out.is_empty() && bits == 0 {
                return None;
            }
            pad += 1;
            continue;
        }
        if pad != 0 {
            return None;
        }
        let n = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        carry = (carry << 6) | u16::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((carry >> bits) as u8);
        }
    }
    match (bits, pad) {
        (0, _) | (4, 2) | (2, 1) => Some(out),
        _ => None,
    }
}

pub fn data_url_bytes(url: &str) -> Option<(String, Vec<u8>)> {
    let (header, encoded) = url.split_once(',')?;
    let lower = header.to_ascii_lowercase();
    let mime = lower.strip_prefix("data:")?.split(';').next()?.trim();
    if !matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    ) || !lower.contains(";base64")
    {
        return None;
    }
    Some((mime.to_owned(), decode_base64(encoded)?))
}

fn has_audio(v: &Value) -> bool {
    v.as_array()
        .is_some_and(|parts| parts.iter().any(|p| p["type"] == "input_audio"))
}

fn strip_audio(v: &mut Value) {
    if let Some(parts) = v.as_array_mut() {
        for part in parts {
            if part["type"] == "input_audio" {
                *part = json!({"type":"text","text":"[audio omitted: not kept after the request settled]"})
            }
        }
    }
}

pub fn carries_audio(payload: &Value) -> bool {
    has_audio(&payload["text"])
        || payload["api_turn_v1"]["history"]
            .as_array()
            .is_some_and(|rows| {
                rows.iter()
                    .any(|m| has_audio(&m["content"]) || has_audio(&m["api_content"]))
            })
}

pub fn history_without_audio(history: &Value) -> Value {
    let mut out = history.clone();
    if let Some(rows) = out.as_array_mut() {
        for m in rows {
            for key in ["content", "api_content"] {
                if let Some(v) = m.get_mut(key) {
                    strip_audio(v)
                }
            }
        }
    }
    out
}

pub fn compacted_api_payload(payload: &Value, request_id: &str) -> Option<Value> {
    let data = payload["api_turn_v1"].as_object()?;
    let mut out = payload.clone();
    if let Some(text) = out.get_mut("text") {
        strip_audio(text);
        if let (Some(parts), Some(media)) = (
            text.as_array_mut(),
            data.get("media").and_then(Value::as_array),
        ) {
            let mut refs = media.iter();
            for part in parts {
                if part["type"] != "image_url" {
                    continue;
                }
                let Some((_, bytes)) = part["image_url"]["url"].as_str().and_then(data_url_bytes)
                else {
                    continue;
                };
                let Some(reference) = refs.next() else { break };
                let digest = format!("{:x}", Sha256::digest(bytes));
                if reference["sha256"] == digest {
                    part["image_url"]["url"] = format!("{RETAINED}{digest}").into();
                }
            }
        }
    }
    if let Some(history) = data.get("history").filter(|v| v.is_array()) {
        out["api_turn_v1"]["history"] = if request_id.starts_with("responses:") {
            history_without_audio(history)
        } else {
            Value::Null
        };
        if out.get("text").is_none() && out["api_turn_v1"]["history"] != *history {
            out["text"] = Value::Null;
        }
    }
    (out != *payload).then_some(out)
}

pub fn lookup_mime_ext(key: &str) -> Option<&'static str> {
    match key {
        "image/png" => Some(".png"),
        "image/jpeg" => Some(".jpg"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Payload {
        text,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        history,
        media,
    }
    Part {
        image_url || {},
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Part {
        image_url,
    }
    Payload {
        api_turn_v1,
    }
    Reference {
        sha256,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Payload {
        api_turn_v1,
    }
}
