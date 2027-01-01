//! Whole-call secret refusal, per-URL policy and ordered reconstruction.
use super::{
    web_tools::{Approved, WebHost},
    web_tools_truncate::{effective_char_limit, trim_result},
};
use crate::{
    plugins::web::{
        _common::{page_error, public_web_url, search_fail, MAX_CONTENT_BYTES, MAX_URL_BYTES},
        exa::provider::ExaWebSearchProvider,
    },
    utils::url_safety::normalize_url_for_request,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub fn web_extract_url(item: &Value) -> Option<&str> {
    item.as_str()
        .or_else(|| item["url"].as_str().filter(|s| !s.is_empty()))
        .or_else(|| item["href"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
pub(super) fn allowed_url(host: &impl WebHost, url: &str) -> bool {
    public_web_url(url)
        && host.secret_free(url)
        && host.secret_free(&normalize_url_for_request(url))
        && host.website_allowed(url)
}
pub fn extract(host: &mut impl WebHost, items: &[Value], char_limit: Option<i64>) -> Value {
    if !(1..=5).contains(&items.len()) {
        return search_fail("web_extract accepts 1 to 5 URLs");
    }
    if host.interrupted() {
        return search_fail("Interrupted");
    }
    let mut rows = vec![Value::Null; items.len()];
    let mut candidates = Vec::new();
    // Complete every local disclosure check before allowing even a DNS lookup.
    for (i, item) in items.iter().enumerate() {
        let Some(raw) = web_extract_url(item) else {
            rows[i] = page_error("", &format!("Invalid URL item at index {i}"));
            continue;
        };
        if raw.len() > MAX_URL_BYTES {
            return search_fail("URL exceeds size limit");
        }
        let url = normalize_url_for_request(raw);
        if !host.secret_free(raw) || !host.secret_free(&url) {
            return search_fail("Blocked: URL may contain secrets");
        }
        if !public_web_url(&url) || raw.chars().any(char::is_control) {
            rows[i] = page_error("", "Blocked: invalid or non-public URL");
            continue;
        }
        candidates.push((i, url));
    }
    let mut positions: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut requested = Vec::new();
    for (i, url) in candidates {
        if !host.website_allowed(&url) {
            rows[i] = page_error(&url, "Blocked by website or network policy");
            continue;
        }
        if !positions.contains_key(&url) {
            requested.push(url.clone());
        }
        positions.entry(url).or_default().push(i);
    }
    if !requested.is_empty() {
        let results = ExaWebSearchProvider.extract(&mut Approved(&mut *host), &requested);
        if host.interrupted() {
            return search_fail("Interrupted");
        }
        let limit = effective_char_limit(char_limit, host.configured_char_limit());
        let mut remaining = MAX_CONTENT_BYTES;
        for (index, requested_url) in requested.iter().enumerate() {
            let result = match results.get(index) {
                None => page_error(
                    requested_url,
                    "Extract backend returned no result for this URL",
                ),
                Some(row) if !row["error"].is_null() => page_error(
                    requested_url,
                    row["error"].as_str().unwrap_or("Extraction failed"),
                ),
                Some(row)
                    if !row["url"]
                        .as_str()
                        .is_some_and(|url| allowed_url(host, url)) =>
                {
                    page_error(requested_url, "Blocked by final URL policy")
                }
                Some(row) => trim_result(row, limit, |url, text| host.store_text(url, text)),
            };
            let size = result["content"].as_str().unwrap_or("").len();
            for &i in &positions[requested_url] {
                if size > remaining {
                    rows[i] = page_error(requested_url, "Content budget exhausted");
                } else {
                    remaining -= size;
                    rows[i] = result.clone();
                }
            }
        }
    }
    json!({"results":rows})
}

pub const DEFAULT_EXTRACT_TIMEOUT_S: f64 = 120.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        source_url ["sourceURL"],
    }
    PolicyBlock {
        message || "Blocked by website policy",
    }
    Value {
        href,
        url,
    }
}

crate::native::inputs::required! {
    Blocked {
        host,
        message,
        rule,
    }
    Fetched {
        url,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Value {
        url_or_href ["url", "href"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fetched {
        content => "",
        error,
        metadata,
        raw_content => "",
        title => "",
        url,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_blocked_by_policy ["blocked_by_policy"],
    }
}
