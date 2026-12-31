//! Convert ACP prompt parts without fetching remote URIs or opening files implicitly.
use super::session::translate_acp_cwd;
use serde_json::{json, Value};
use std::path::PathBuf;
pub const MAX_ACP_RESOURCE_BYTES: usize = 512 * 1024;
pub trait ResourceReader {
    /// Check the workspace grant and open a pinned local file. Return at most limit bytes and its original size.
    fn read_permitted(&self, path: &std::path::Path, limit: usize) -> Option<(Vec<u8>, usize)>;
}
impl ResourceReader for () {
    fn read_permitted(&self, _: &std::path::Path, _: usize) -> Option<(Vec<u8>, usize)> {
        None
    }
}
pub fn path_from_file_uri(uri: &str) -> Option<PathBuf> {
    let raw = uri.trim();
    let s = if let Some(rest) = raw.strip_prefix("file://") {
        if rest.starts_with('/') {
            rest
        } else {
            rest.strip_prefix("localhost")
                .filter(|s| s.starts_with('/'))?
        }
    } else {
        raw.strip_prefix("file:").unwrap_or(raw)
    };
    let mut bytes = vec![];
    let mut it = s.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hi = char::from(it.next()?).to_digit(16)?;
            let lo = char::from(it.next()?).to_digit(16)?;
            bytes.push((hi * 16 + lo) as u8);
        } else {
            bytes.push(b);
        }
    }
    let decoded = String::from_utf8(bytes).ok()?.replace('\\', "/");
    if decoded.is_empty()
        || decoded.starts_with("//")
        || decoded.contains(['?', '#'])
        || decoded.chars().any(char::is_control)
        || decoded.split('/').any(|s| s == "..")
    {
        return None;
    }
    let path = decoded
        .strip_prefix('/')
        .filter(|s| s.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(&decoded);
    if path.contains(':')
        && !(path.as_bytes().first()?.is_ascii_alphabetic()
            && path.get(1..3) == Some(":/")
            && !path[2..].contains(':'))
    {
        return None;
    }
    Some(translate_acp_cwd(path, !cfg!(windows)).into())
}
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
fn encode(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = u32::from_be_bytes([0, c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)]);
        for i in 0..4 {
            out.push(if i > c.len() {
                '='
            } else {
                ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}
fn decode(raw: &str) -> Option<Vec<u8>> {
    if raw.len() > MAX_ACP_RESOURCE_BYTES.div_ceil(3) * 4 || raw.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u16, 0);
    for b in raw.trim_end_matches('=').bytes() {
        let n = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u16::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (out.len() <= MAX_ACP_RESOURCE_BYTES && encode(&out) == raw).then_some(out)
}
fn mime(v: &Value) -> String {
    v["mimeType"]
        .as_str()
        .or_else(|| v["mime_type"].as_str())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}
fn text(body: &str) -> Value {
    json!({"type":"text","text":body})
}
fn image(bytes: &[u8], kind: &str) -> Option<Value> {
    if !matches!(
        kind,
        "image/jpeg"
            | "image/png"
            | "image/gif"
            | "image/webp"
            | "image/bmp"
            | "image/avif"
            | "image/heic"
    ) || bytes.len() > MAX_ACP_RESOURCE_BYTES
        || !crate::gateway::platforms::base_image_sniff::looks_like_image(bytes)
    {
        return None;
    }
    Some(
        json!({"type":"image_url","image_url":{"url":format!("data:{kind};base64,{}",encode(bytes))}}),
    )
}
fn resource(v: &Value, reader: &impl ResourceReader, link: bool) -> Vec<Value> {
    let uri = v["uri"].as_str().unwrap_or("").trim();
    let path = path_from_file_uri(uri);
    let leaf = path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("resource");
    let name = v["name"].as_str().unwrap_or("").trim();
    let title = v["title"].as_str().unwrap_or("").trim();
    let display = if !name.is_empty() && !title.is_empty() && title != name {
        format!("{title} ({name})")
    } else {
        [title, name, leaf]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("resource")
            .to_string()
    };
    let safe_uri = if path.is_some() {
        uri
    } else {
        "[external resource]"
    };
    let note = |body: &str| {
        vec![text(&format!(
            "[Attached file: {display}]\nURI: {safe_uri}\n\n{body}"
        ))]
    };
    let mut kind = mime(v);
    let data = if link {
        let Some(path) = path else {
            return note("[Resource link only]");
        };
        if !kind.starts_with("image/") {
            if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
                if let Some(mime) =
                    lookup_image_suffix_mime(&format!(".{}", ext.to_ascii_lowercase()))
                {
                    kind = mime.into();
                }
            }
        }
        reader.read_permitted(&path, MAX_ACP_RESOURCE_BYTES)
    } else if let Some(body) = v["text"].as_str() {
        Some((
            body.as_bytes()[..body.len().min(MAX_ACP_RESOURCE_BYTES)].to_vec(),
            body.len(),
        ))
    } else {
        v["blob"].as_str().and_then(decode).map(|b| {
            let n = b.len();
            (b, n)
        })
    };
    let Some((data, size)) = data else {
        return note("[Resource unavailable]");
    };
    if data.len() != size.min(MAX_ACP_RESOURCE_BYTES) {
        return note("[Incomplete resource]");
    }
    if kind.starts_with("image/") {
        if size <= MAX_ACP_RESOURCE_BYTES {
            if let Some(part) = image(&data, &kind) {
                return vec![
                    text(&format!("[Attached image: {display}]\nURI: {safe_uri}")),
                    part,
                ];
            }
        }
        return note("[Image omitted]");
    }
    if data.contains(&0) && !kind.starts_with("text/") && !matches_text_resource_mime_types(&kind) {
        return note("[Binary file omitted]");
    }
    let mut body = String::from_utf8_lossy(&data)
        .trim_start_matches('\u{feff}')
        .to_string();
    if size > data.len() {
        body.push_str(&format!("\n[Truncated to {} of {size} bytes]", data.len()));
    }
    note(&body)
}
pub fn content_blocks_to_openai_user_content(
    prompt: &[Value],
    reader: &impl ResourceReader,
) -> Value {
    let mut parts = Vec::new();
    for v in prompt {
        match v["type"].as_str() {
            Some("text") => {
                if let Some(s) = v["text"].as_str().filter(|s| !s.is_empty()) {
                    parts.push(text(s));
                }
            }
            Some("resource_link") => parts.extend(resource(v, reader, true)),
            Some("resource") if v["resource"].is_object() => {
                parts.extend(resource(&v["resource"], reader, false))
            }
            Some("image") => {
                let mut kind = mime(v);
                let raw = v["data"].as_str().unwrap_or("");
                let b64 = if let Some((header, data)) = raw
                    .strip_prefix("data:")
                    .and_then(|s| s.split_once(";base64,"))
                {
                    kind = header.into();
                    data
                } else {
                    raw
                };
                if kind.is_empty() {
                    kind = "image/png".into();
                }
                parts.push(
                    decode(b64)
                        .and_then(|b| image(&b, &kind))
                        .unwrap_or_else(|| text("[Image omitted]")),
                );
            }
            _ => {}
        }
    }
    if parts.iter().all(|v| v["type"] == "text") {
        return Value::String(
            parts
                .iter()
                .filter_map(|v| v["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    Value::Array(parts)
}

pub fn matches_text_resource_mime_types(value: &str) -> bool {
    matches!(
        value,
        "application/json"
            | "application/javascript"
            | "application/typescript"
            | "application/xml"
            | "application/x-yaml"
            | "application/yaml"
            | "application/toml"
            | "application/sql"
    )
}

pub fn lookup_image_suffix_mime(key: &str) -> Option<&'static str> {
    match key {
        ".png" => Some("image/png"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".gif" => Some("image/gif"),
        ".webp" => Some("image/webp"),
        ".bmp" => Some("image/bmp"),
        ".svg" => Some("image/svg+xml"),
        _ => None,
    }
}
