//! Shared result shapes and content budgets. All sizes are UTF-8 bytes.
use crate::utils::{
    url_safety::{http_url_syntax_error, is_blocked_ip},
    urls::base_url_hostname,
};
use serde_json::{json, Value};

pub const SEARCH_LIMIT_CAP: usize = 20;
pub const MAX_URL_BYTES: usize = 2048;
pub const MAX_TITLE_BYTES: usize = 512;
pub const MAX_HIGHLIGHT_BYTES: usize = 2048;
pub const MAX_DOCUMENT_BYTES: usize = 16 * 1024;
pub const MAX_CONTENT_BYTES: usize = 64 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

pub fn clip(s: &str, limit: usize) -> &str {
    let mut end = limit.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
/// Syntactic screening only. The transport must also authorize data disclosure.
pub fn public_web_url(url: &str) -> bool {
    if url.len() > MAX_URL_BYTES || url.trim() != url || http_url_syntax_error(url).is_some() {
        return false;
    }
    let host = base_url_hostname(url);
    if let Ok(ip) = host.parse() {
        return !is_blocked_ip(ip);
    }
    host.contains('.')
        && !matches!(host.as_str(), "metadata.goog" | "metadata.google.internal")
        && ![".internal", ".localhost", ".local", ".home.arpa"]
            .iter()
            .any(|s| host.ends_with(*s))
}

pub fn search_ok(rows: Vec<Value>) -> Value {
    json!({"success":true,"data":{"web":rows}})
}
pub fn search_fail(message: &str) -> Value {
    json!({"success":false,"error":message})
}
pub fn web_hit(url: &str, title: &str, description: &str, position: usize) -> Value {
    json!({"url":url,"title":clip(title,MAX_TITLE_BYTES),"description":clip(description,MAX_HIGHLIGHT_BYTES),"position":position})
}
pub fn document(url: &str, title: &str, content: &str, source: Option<&str>) -> Value {
    let title = clip(title, MAX_TITLE_BYTES);
    let text = clip(content, MAX_DOCUMENT_BYTES);
    json!({"url":url,"title":title,"content":text,"raw_content":text,"metadata":{"sourceURL":source.unwrap_or(url),"title":title}})
}
/// Remove the legacy duplicate before including a document in model context.
pub fn context_document(doc: &Value) -> Value {
    let mut out = doc.clone();
    if let Some(v) = out.as_object_mut() {
        v.remove("raw_content");
    }
    out
}
pub fn page_error(url: &str, error: &str) -> Value {
    json!({"url":url,"title":"","content":"","error":error})
}
pub fn extract_fail(urls: &[String], error: &str) -> Vec<Value> {
    urls.iter()
        .take(SEARCH_LIMIT_CAP)
        .map(|s| page_error(if public_web_url(s) { s } else { "" }, error))
        .collect()
}
pub fn is_origin_http_error(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("HTTP ") else {
        return false;
    };
    rest.get(..3)
        .is_some_and(|code| code.bytes().all(|b| b.is_ascii_digit()))
        && rest
            .get(3..)
            .and_then(|t| t.strip_prefix(" from origin"))
            .is_some_and(|t| t.is_empty() || t.starts_with(':'))
}
pub fn origin_http_error(status: u16, reason: Option<&str>) -> Option<String> {
    if status < 400 {
        return None;
    }
    let mut msg = format!("HTTP {status} from origin");
    if let Some(detail) = reason.map(str::trim).filter(|s| !s.is_empty()) {
        msg.push_str(": ");
        msg.push_str(clip(detail, 160));
    }
    Some(msg)
}
pub fn exa_crawl_status(tag: &str) -> Option<u16> {
    let (prefix, reason) = tag.trim_end().rsplit_once("CRAWL_")?;
    if prefix.ends_with(|c: char| c == '_' || c.is_alphanumeric()) {
        return None;
    }
    if reason == "NOT_FOUND" {
        return Some(404);
    }
    let digits = reason.strip_prefix("HTTP_")?;
    if digits.len() != 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}
pub fn vendor_error_entry(url: &str, status: Option<u16>, tag: &str) -> Value {
    let error = status
        .and_then(|n| origin_http_error(n, None))
        .unwrap_or_else(|| {
            if !tag.is_empty()
                && tag.len() <= 80
                && tag
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            {
                tag.to_owned()
            } else {
                "extraction failed".to_owned()
            }
        });
    let mut row = page_error(url, &error);
    row["metadata"] = json!({"sourceURL":url});
    row
}
