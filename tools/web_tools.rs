//! Exa-only tools. An authenticated host authorizes the exact HTTP payload.
use super::{
    web_tools_extract::{allowed_url, extract},
    web_tools_truncate::convert_base64_images_to_links,
};
use crate::plugins::web::{
    _common::{search_fail, SEARCH_LIMIT_CAP},
    exa::provider::{Endpoint, ExaHttp, ExaWebSearchProvider, HttpError},
};
use serde_json::{json, Value};

pub trait WebHost: ExaHttp {
    /// Authorize this particular search or extraction, including disclosure of the body to Exa.
    fn authorize(&mut self, endpoint: Endpoint, body: &Value) -> bool;
    /// Local secret scan, including percent-decoded and normalized forms. False on uncertainty.
    fn secret_free(&self, value: &str) -> bool;
    /// Enforce website policy and public-address checks, including DNS when required.
    fn website_allowed(&self, url: &str) -> bool;
    fn interrupted(&self) -> bool {
        false
    }
    fn configured_char_limit(&self) -> Option<i64> {
        None
    }
    /// Optional session-local storage. Only return an agent-visible path.
    fn store_text(&mut self, _url: &str, _text: &str) -> Option<String> {
        None
    }
}

pub(super) struct Approved<'a, H>(pub &'a mut H);
impl<H: WebHost> ExaHttp for Approved<'_, H> {
    fn post_json(
        &mut self,
        endpoint: Endpoint,
        body: &Value,
        max_response_bytes: usize,
    ) -> Result<Vec<u8>, HttpError> {
        if self.0.interrupted() {
            return Err(HttpError::Cancelled);
        }
        if !self.0.authorize(endpoint, body) {
            return Err(HttpError::Denied);
        }
        if self.0.interrupted() {
            return Err(HttpError::Cancelled);
        }
        let reply = self.0.post_json(endpoint, body, max_response_bytes)?;
        if self.0.interrupted() {
            return Err(HttpError::Cancelled);
        }
        Ok(reply)
    }
}
pub fn web_search_tool(host: &mut impl WebHost, query: &str, limit: Option<i64>) -> String {
    search(host, query, limit, None)
}
use super::web_result_cache::SearchMemo;
/// The host must bind the scope to the profile, principal, and current policy.
pub struct SearchCache<'a> {
    pub memo: &'a SearchMemo,
    pub scope: &'a str,
    pub config: &'a Value,
}
pub fn search(
    host: &mut impl WebHost,
    query: &str,
    limit: Option<i64>,
    cache: Option<SearchCache<'_>>,
) -> String {
    if host.interrupted() {
        return search_fail("Interrupted").to_string();
    }
    if query.len() > 8192 || !host.secret_free(query) {
        return search_fail("Search query not permitted").to_string();
    }
    if query.trim().is_empty() {
        return search_fail("web_search needs a non-empty query string.").to_string();
    }
    let n = limit.unwrap_or(5).clamp(1, SEARCH_LIMIT_CAP as i64) as usize;
    let mut result = match cache {
        Some(c) => c
            .memo
            .search(Some(c.scope), "exa", query, n, c.config, |count| {
                ExaWebSearchProvider.search(&mut Approved(&mut *host), query, count)
            }),
        None => ExaWebSearchProvider.search(&mut Approved(&mut *host), query, n),
    };
    if host.interrupted() {
        return search_fail("Interrupted").to_string();
    }
    if let Some(rows) = result
        .pointer_mut("/data/web")
        .and_then(Value::as_array_mut)
    {
        rows.retain(|r| r["url"].as_str().is_some_and(|url| allowed_url(host, url)));
        for (i, row) in rows.iter_mut().enumerate() {
            row["position"] = json!(i + 1);
            for key in ["title", "description"] {
                row[key] = json!(convert_base64_images_to_links(
                    row[key].as_str().unwrap_or("")
                ));
            }
        }
    }
    result.to_string()
}
pub fn web_extract_tool(
    host: &mut impl WebHost,
    urls: &[Value],
    format: Option<&str>,
    char_limit: Option<i64>,
) -> String {
    if !matches!(format, None | Some("text" | "markdown")) {
        return search_fail("Unsupported extract format").to_string();
    }
    extract(host, urls, char_limit).to_string()
}
pub fn web_search_schema() -> Value {
    json!({"name":"web_search","description":"Search Exa and return URLs, titles and content excerpts.",
        "parameters":{"type":"object","properties":{"query":{"type":"string","minLength":1},
            "limit":{"type":"integer","minimum":1,"maximum":SEARCH_LIMIT_CAP,"default":5}},"required":["query"]}})
}
pub fn web_extract_schema() -> Value {
    json!({"name":"web_extract","description":"Read bounded page text via Exa. Long pages return head and tail excerpts.",
        "parameters":{"type":"object","properties":{"urls":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":5},
            "char_limit":{"type":"integer","minimum":2000,"maximum":500000,"default":15000}},"required":["urls"]}})
}

pub const ORDERED_WEB_CHECK_SKIP: &[&str] = &["xai"];

crate::native::inputs::fields! {
    Args {
        char_limit,
        limit => 5,
        query => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Resp {
        error => "",
        success,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    DataBlock {
        web => [],
    }
    ResponseData {
        data,
    }
}

crate::native::inputs::required! {
    DebugCallData {
        processing_applied,
    }
}

crate::native::inputs::assign! {
    DebugCallData {
        set_error ["error"],
        set_final_response_size ["final_response_size"],
        set_original_response_size ["original_response_size"],
        set_pages_extracted ["pages_extracted"],
        set_results_count ["results_count"],
    }
}

crate::native::inputs::checks! {
    Resp {
        has_success ["success"] truthy,
    }
}
