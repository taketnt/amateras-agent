//! Local image staging and stable request fingerprints. Remote references require an existing cache hit.
use crate::gateway::{
    platforms::media_cache::{cache_media_bytes, Cache},
    session_ingress_media::{sniff_image_mime, ATTACHMENT_LIMIT},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
const INVALID: &str = "acp_content_invalid";
fn parts(content: &Value) -> Result<Vec<(&'static str, &str)>, &'static str> {
    if let Some(text) = content.as_str() {
        return Ok(vec![("text", text)]);
    }
    content
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|p| {
            if let Some(s) = p.as_str() {
                return Ok(("text", s));
            }
            if p["type"] == "text" {
                Ok(("text", p["text"].as_str().ok_or(INVALID)?))
            } else {
                Ok(("image", p["image_url"]["url"].as_str().ok_or(INVALID)?))
            }
        })
        .collect()
}
pub fn submit_fingerprint(sid: &str, content: &Value) -> Result<(String, String), &'static str> {
    let mut digest = Sha256::new();
    for (kind, value) in parts(content)? {
        digest.update(kind.as_bytes());
        digest.update((value.chars().count() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    Ok((sid.into(), format!("{:x}", digest.finalize())))
}
fn decode(input: &str, max: usize) -> Result<Vec<u8>, &'static str> {
    if input.len() % 4 != 0 || input.len() / 4 > max / 3 + 1 {
        return Err(INVALID);
    }
    let mut out = Vec::new();
    for (i, chunk) in input.as_bytes().chunks_exact(4).enumerate() {
        let mut bits = 0u32;
        let mut pad = 0;
        for (j, &b) in chunk.iter().enumerate() {
            let digit = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if j >= 2 && i + 1 == input.len() / 4 => {
                    pad += 1;
                    0
                }
                _ => return Err(INVALID),
            };
            if pad > 0 && b != b'=' {
                return Err(INVALID);
            }
            bits = (bits << 6) | u32::from(digit);
        }
        out.extend_from_slice(&bits.to_be_bytes()[1..4 - pad]);
        if out.len() > max {
            return Err(INVALID);
        }
    }
    Ok(out)
}
pub fn stage_user_content(
    content: &Value,
    cache: &dyn Cache,
    max: usize,
    cached: impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<(String, Vec<Value>), &'static str> {
    let mut texts = Vec::new();
    let mut files = Vec::new();
    for (kind, value) in parts(content)? {
        if kind == "text" {
            texts.push(value.to_owned());
            continue;
        }
        if files.len() >= ATTACHMENT_LIMIT {
            return Err(INVALID);
        }
        let bytes = if value.starts_with("data:") {
            let (header, b64) = value.split_once(',').ok_or(INVALID)?;
            if !header.ends_with(";base64") {
                return Err(INVALID);
            }
            decode(b64, max)?
        } else {
            if value.contains(['?', '#', '@', '\\'])
                || value.contains(char::is_control)
                || !(value.starts_with("https://") || value.starts_with("http://"))
            {
                texts.push("[Image omitted: invalid image reference]".into());
                continue;
            }
            let Some(bytes) = cached(value) else {
                texts.push(format!("[Image attached: {value}]"));
                continue;
            };
            bytes
        };
        let Some(mime) = sniff_image_mime(&bytes) else {
            texts.push("[Image omitted: unsupported image format]".into());
            continue;
        };
        match cache_media_bytes(
            cache,
            &bytes,
            mime,
            "",
            Some("image"),
            &BTreeMap::new(),
            max,
        ) {
            Ok(path) => files.push(json!({"path":path,"mime":mime})),
            Err(_) => texts.push("[Image omitted: could not stage image]".into()),
        }
    }
    Ok((texts.join("\n"), files))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Part {
        image_url,
        text,
    }
}

crate::native::inputs::checks! {
    Part {
        type_is_text ["type"] eq => "text",
    }
}
