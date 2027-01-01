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

pub fn http_status_detail(status: u16, body: &str) -> String {
    let text = body.trim();
    if text.is_empty() {
        format!("HTTP {status}")
    } else {
        crate::agent::redact::diagnostic(clip(text, MAX_DOCUMENT_BYTES))
    }
}
pub fn with_origin_status(mut entry: Value, status: u16, reason: Option<&str>) -> Value {
    if let (Some(map), Some(error)) = (entry.as_object_mut(), origin_http_error(status, reason)) {
        map.insert("error".into(), error.into());
    }
    entry
}
pub fn titled_rows(rows: &[Value], description_key: &str) -> Vec<Value> {
    fn field(v: Option<&Value>) -> String {
        match v {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        }
    }
    rows.iter()
        .filter_map(|row| {
            let url = row["url"].as_str()?;
            public_web_url(url).then_some((url, row))
        })
        .take(SEARCH_LIMIT_CAP)
        .enumerate()
        .map(|(i, (url, row))| {
            web_hit(
                url,
                &field(row.get("title")),
                &field(row.get(description_key)),
                i + 1,
            )
        })
        .collect()
}
pub fn setup_schema(
    name: &str,
    badge: &str,
    tag: &str,
    key: Option<(&str, &str, &str, bool)>,
) -> Value {
    let mut keys = vec![];
    if let Some((env, prompt, url, optional)) = key.filter(|(env, ..)| !env.is_empty()) {
        let mut item = json!({"key":env,"prompt":prompt,"url":url});
        if optional {
            item["optional"] = true.into()
        }
        keys.push(item);
    }
    json!({"name":name,"badge":badge,"tag":tag,"env_vars":keys})
}
pub fn keyless_variant_schema(
    display: &str,
    key: &str,
    url: &str,
    free_tag: &str,
    paid_tag: &str,
) -> Value {
    let mut paid = setup_schema(
        &format!("{display} · Paid (API key)"),
        "paid",
        paid_tag,
        Some((key, &format!("{display} API key"), url, false)),
    );
    paid["web_tier"] = "paid".into();
    let mut free = setup_schema(
        &format!("{display} · Free (keyless)"),
        "free · no key",
        free_tag,
        None,
    );
    free["web_tier"] = "free".into();
    free["variants"] = json!([paid]);
    free
}
pub enum Failure<'a> {
    Invalid(&'a str),
    SdkMissing(&'a str),
    Request(&'a str),
}
impl Failure<'_> {
    fn message(&self, vendor: &str, kind: &str) -> String {
        let raw = match self {
            Self::Invalid(reason) => reason.to_string(),
            Self::SdkMissing(reason) => format!("{vendor} SDK not installed: {reason}"),
            Self::Request(reason) => format!("{vendor} {kind} failed: {reason}"),
        };
        crate::agent::redact::diagnostic(&raw)
    }
}
pub fn run_search<'a>(
    vendor: &str,
    interrupted: bool,
    body: impl FnOnce() -> Result<Value, Failure<'a>>,
) -> Value {
    if interrupted {
        return search_fail("Interrupted");
    }
    body().unwrap_or_else(|error| search_fail(&error.message(vendor, "search")))
}
pub fn run_extract<'a>(
    vendor: &str,
    urls: &[String],
    interrupted: bool,
    body: impl FnOnce() -> Result<Vec<Value>, Failure<'a>>,
) -> Vec<Value> {
    if interrupted {
        return extract_fail(urls, "Interrupted");
    }
    body().unwrap_or_else(|error| extract_fail(urls, &error.message(vendor, "extract")))
}

crate::native::patterns::compiled!(
    ORIGIN_HTTP_ERROR_PATTERN,
    r#"\A(?:HTTP \d{3} from origin(?::|$))"#
);

crate::native::patterns::compiled!(
    EXA_CRAWL_STATUS_PATTERN,
    r#"\bCRAWL_(?:HTTP_(\d{3})|(NOT_FOUND))\s*$"#
);

crate::native::patterns::compiled!(
    KEENABLE_ORIGIN_MESSAGE_PATTERN,
    r#"(?i)\A(?:the (?:target server|page does not exist)\b)"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        message || "",
    }
}

crate::native::inputs::assign! {
    Entry {
        set_error ["error"],
    }
    Key {
        set_optional ["optional"] => true,
    }
}

crate::native::inputs::normalized! {
    Data {
        message_strip ["message"] trim true true => "",
    }
}
