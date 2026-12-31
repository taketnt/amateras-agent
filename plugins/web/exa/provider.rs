//! Exa search with excerpts and per-page extraction. No SDK, key lookup or fallback.
use super::super::_common::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    Search,
    Contents,
}
impl Endpoint {
    pub fn url(self) -> &'static str {
        match self {
            Self::Search => "https://api.exa.ai/search",
            Self::Contents => "https://api.exa.ai/contents",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpError {
    Denied,
    Cancelled,
    TooLarge,
    Status(u16),
    Transport,
    InvalidResponse,
}
impl HttpError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Denied => "Exa request not authorized",
            Self::Cancelled => "Interrupted",
            Self::TooLarge => "Exa response exceeds byte limit",
            Self::Status(429) => "Exa API rate limit",
            Self::Status(401 | 403) => "Exa API authorization failed",
            Self::InvalidResponse => "Invalid Exa response",
            _ => "Exa request failed",
        }
    }
}
/// Host must approve each disclosure and authenticate directly to the fixed endpoint.
/// Reject redirects, enforce a timeout and the decoded byte limit while reading,
/// and report non-2xx as Status. Never return request headers or error bodies.
pub trait ExaHttp {
    fn post_json(
        &mut self,
        endpoint: Endpoint,
        body: &Value,
        max_response_bytes: usize,
    ) -> Result<Vec<u8>, HttpError>;
}
fn post(host: &mut impl ExaHttp, endpoint: Endpoint, body: &Value) -> Result<Value, HttpError> {
    let raw = host.post_json(endpoint, body, MAX_RESPONSE_BYTES)?;
    if raw.len() > MAX_RESPONSE_BYTES {
        return Err(HttpError::TooLarge);
    }
    let v: Value = serde_json::from_slice(&raw).map_err(|_| HttpError::InvalidResponse)?;
    if !v["results"].is_array() && !v["statuses"].is_array() {
        return Err(HttpError::InvalidResponse);
    }
    Ok(v)
}
pub fn crawl_status(error: &Value) -> Option<u16> {
    ["httpStatusCode", "http_status_code"]
        .iter()
        .find_map(|&key| {
            let v = &error[key];
            v.as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .or_else(|| v.as_str()?.parse().ok())
                .filter(|n| *n != 0)
        })
        .or_else(|| exa_crawl_status(error["tag"].as_str()?))
}
fn excerpt(row: &Value) -> String {
    let mut out = String::new();
    for piece in row["highlights"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let free = MAX_HIGHLIGHT_BYTES - out.len();
        if free <= 1 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(clip(piece, MAX_HIGHLIGHT_BYTES - out.len()));
    }
    if out.is_empty() {
        out.push_str(clip(
            row["text"].as_str().unwrap_or("").trim(),
            MAX_HIGHLIGHT_BYTES,
        ));
    }
    out
}

#[derive(Default, Clone, Copy)]
pub struct ExaWebSearchProvider;
impl ExaWebSearchProvider {
    pub const NAME: &'static str = "exa";
    pub const DISPLAY_NAME: &'static str = "Exa";
    pub const KEY_ENV: &'static str = "EXA_API_KEY";
    pub fn supports_search(&self) -> bool {
        true
    }
    pub fn supports_extract(&self) -> bool {
        true
    }
    pub fn is_keyless_available(&self) -> bool {
        false
    }
    pub fn get_setup_schema(&self) -> Value {
        let mut schema = setup_schema(
            Self::DISPLAY_NAME,
            "paid",
            "Web search with highlights and bounded page text",
            Some((Self::KEY_ENV, "Exa API key", "https://exa.ai", false)),
        );
        schema["web_tier"] = "paid".into();
        schema
    }
    pub fn search_request(query: &str, limit: usize) -> Result<Value, &'static str> {
        let query = query.trim();
        if query.is_empty() || query.len() > 8192 || limit == 0 {
            return Err("Invalid Exa search parameters");
        }
        Ok(
            json!({"query":query,"numResults":limit.min(SEARCH_LIMIT_CAP),"contents":{"highlights":true}}),
        )
    }
    pub fn extract_request(urls: &[String]) -> Result<Value, &'static str> {
        if urls.is_empty()
            || urls.len() > SEARCH_LIMIT_CAP
            || !urls.iter().all(|s| public_web_url(s))
        {
            return Err("Expected 1 to 20 public HTTP(S) URLs");
        }
        Ok(json!({"urls":urls,"text":{"maxCharacters":MAX_DOCUMENT_BYTES}}))
    }
    pub fn search_results(response: &Value, limit: usize) -> Value {
        let Some(raw) = response["results"].as_array() else {
            return search_fail("Invalid Exa response");
        };
        let mut rows = Vec::new();
        for row in raw {
            if rows.len() >= limit.min(SEARCH_LIMIT_CAP) {
                break;
            }
            let Some(url) = row["url"].as_str().filter(|s| public_web_url(s)) else {
                continue;
            };
            let description = excerpt(row);
            if description.is_empty() {
                continue;
            }
            rows.push(web_hit(
                url,
                row["title"].as_str().unwrap_or(""),
                &description,
                rows.len() + 1,
            ));
        }
        if rows.is_empty() && !raw.is_empty() {
            return search_fail("Exa returned no usable excerpts");
        }
        search_ok(rows)
    }
    pub fn extract_results(response: &Value, urls: &[String]) -> Vec<Value> {
        if let Err(e) = Self::extract_request(urls) {
            return vec![page_error("", e)];
        }
        let mut out = Vec::new();
        let mut remaining = MAX_CONTENT_BYTES;
        let mut seen = BTreeSet::new();
        for url in urls {
            let key = url.as_str();
            if !seen.insert(key) {
                continue;
            }
            if let Some(failed) = response["statuses"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|s| s["id"] == key && s["status"] == "error")
            {
                let e = &failed["error"];
                out.push(vendor_error_entry(
                    key,
                    crawl_status(e),
                    e["tag"].as_str().unwrap_or(""),
                ));
                continue;
            }
            let Some(row) = response["results"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["id"] == key || r["url"] == key)
            else {
                out.push(page_error(key, "No result for URL"));
                continue;
            };
            let Some(canonical) = row["url"].as_str().filter(|s| public_web_url(s)) else {
                out.push(page_error(key, "Invalid final URL"));
                continue;
            };
            let text = row["text"].as_str().unwrap_or("").trim();
            if text.is_empty() {
                out.push(page_error(key, "No page content"));
                continue;
            }
            let part = clip(text, MAX_DOCUMENT_BYTES.min(remaining));
            if part.is_empty() {
                out.push(page_error(key, "Content budget exhausted"));
                continue;
            }
            remaining -= part.len();
            let mut doc = document(
                canonical,
                row["title"].as_str().unwrap_or(""),
                part,
                Some(key),
            );
            if part.len() < text.len() {
                doc["metadata"]["truncated"] = json!(true);
            }
            out.push(doc);
        }
        out
    }
    pub fn search(&self, host: &mut impl ExaHttp, query: &str, limit: usize) -> Value {
        let body = match Self::search_request(query, limit) {
            Ok(v) => v,
            Err(e) => return search_fail(e),
        };
        match post(host, Endpoint::Search, &body) {
            Ok(v) => Self::search_results(&v, limit),
            Err(e) => search_fail(e.message()),
        }
    }
    pub fn extract(&self, host: &mut impl ExaHttp, urls: &[String]) -> Vec<Value> {
        if urls.is_empty() {
            return vec![];
        }
        let body = match Self::extract_request(urls) {
            Ok(v) => v,
            Err(e) => return vec![page_error("", e)],
        };
        match post(host, Endpoint::Contents, &body) {
            Ok(v) => Self::extract_results(&v, urls),
            Err(e) => extract_fail(urls, e.message()),
        }
    }
}
