//! Bounded local media staging. No connector requests are issued.
use crate::{
    gateway::platforms::{
        event::clean_attachment_filename,
        media_cache::{cache_media_bytes, Cache},
    },
    utils::url_safety::http_url_syntax_error,
};
use std::collections::BTreeMap;
pub const MEDIA_MAX_BYTES: usize = 25 * 1024 * 1024;
pub fn upload_retry_delay(status: u16, attempt: usize) -> Option<u64> {
    if !matches!(status, 403 | 408 | 429 | 500 | 502 | 503 | 504) {
        return None;
    }
    [2, 5].get(attempt).copied()
}
pub fn media_base_url(url: &str) -> Result<String, &'static str> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix("/relay").unwrap_or(url);
    let url = if let Some(s) = url.strip_prefix("wss://") {
        format!("https://{s}")
    } else if let Some(s) = url.strip_prefix("ws://") {
        format!("http://{s}")
    } else {
        url.into()
    };
    if http_url_syntax_error(&url).is_some()
        || url.contains(['@', '\\', '?', '#', '%'])
        || url.split('/').any(|p| matches!(p, "." | ".."))
        || url.contains(char::is_whitespace)
    {
        return Err("invalid relay origin");
    }
    if let Some(host) = url.strip_prefix("http://") {
        let authority = host.split('/').next().unwrap_or("");
        if !["localhost", "127.0.0.1", "[::1]"].iter().any(|&h| {
            authority == h
                || authority
                    .strip_prefix(h)
                    .and_then(|s| s.strip_prefix(':'))
                    .is_some_and(|port| port.parse::<u16>().is_ok())
        }) {
            return Err("TLS required");
        }
    } else if !url.starts_with("https://") {
        return Err("invalid relay scheme");
    }
    Ok(url)
}
pub struct RelayMediaClient {
    prefix: String,
}
impl RelayMediaClient {
    pub fn new(url: &str) -> Result<Self, &'static str> {
        Ok(Self {
            prefix: format!("{}/relay/media/", media_base_url(url)?),
        })
    }
    pub fn is_relay_media_url(&self, url: &str) -> bool {
        url.strip_prefix(&self.prefix).is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 512
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
    }
    pub fn localize(
        &self,
        cache: &dyn Cache,
        url: &str,
        MediaResponse {
            suggested_name,
            data,
            declared,
            mime,
            disposition,
        }: MediaResponse<'_>,
    ) -> Option<(String, String)> {
        if !self.is_relay_media_url(url)
            || declared.is_some_and(|n| n != data.len())
            || data.is_empty()
            || data.len() > MEDIA_MAX_BYTES
        {
            return None;
        }
        let mut name = clean_attachment_filename(suggested_name);
        if name.is_empty() {
            name = content_disposition_filename(disposition);
        }
        let path = cache_media_bytes(
            cache,
            data,
            mime,
            &name,
            None,
            &BTreeMap::new(),
            MEDIA_MAX_BYTES,
        )
        .ok()?;
        Some((path, name))
    }
}
fn decode_utf8(raw: &str) -> Option<String> {
    let (charset, body) = raw.split_once('\'')?;
    if !charset.eq_ignore_ascii_case("utf-8") {
        return None;
    }
    let (_, encoded) = body.split_once('\'')?;
    let mut bytes = encoded.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let a = char::from(bytes.next()?).to_digit(16)?;
            let b = char::from(bytes.next()?).to_digit(16)?;
            out.push((16 * a + b) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}
pub fn content_disposition_filename(header: &str) -> String {
    if header.contains(['\r', '\n']) {
        return String::new();
    }
    let mut plain = String::new();
    for item in header.split(';').skip(1) {
        let Some((k, v)) = item.trim().split_once('=') else {
            continue;
        };
        let v = v.trim().trim_matches('"');
        if k.trim().eq_ignore_ascii_case("filename*") {
            if let Some(decoded) = decode_utf8(v) {
                return clean_attachment_filename(&decoded);
            }
        } else if k.trim().eq_ignore_ascii_case("filename") && plain.is_empty() {
            plain = clean_attachment_filename(v);
        }
    }
    plain
}

pub struct MediaResponse<'a> {
    pub suggested_name: &'a str,
    pub data: &'a [u8],
    pub declared: Option<usize>,
    pub mime: &'a str,
    pub disposition: &'a str,
}
