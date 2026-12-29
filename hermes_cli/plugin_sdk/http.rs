//! Policy-gated plugin HTTP. The host must pin a public destination after DNS
//! resolution, disable redirects and enforce both streaming limits before buffering.
use super::services::{Service, Services};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const DEFAULT_MAX_RESPONSE_BYTES: usize = 10 * 1024 * 1024;
pub const ENCODING_SLACK: usize = 64 * 1024;
type Headers = BTreeMap<String, String>;

pub struct PluginHttp<'a> {
    pub services: Services<'a>,
    pub allowed_hosts: &'a [String],
    pub max_response_bytes: usize,
}

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: Headers,
    pub json: Option<Value>,
    pub content: Option<Vec<u8>>,
    pub timeout: f64,
}

pub struct HttpResponse {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

fn permitted_url(url: &str, allowed: &[String]) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    !url.contains(['\\', '#', '?', '@'])
        && !url.contains(char::is_whitespace)
        && !url.contains(char::is_control)
        && host.contains('.')
        && host.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && host.parse::<std::net::IpAddr>().is_err()
        && !host.to_ascii_lowercase().ends_with(".localhost")
        && allowed.iter().any(|h| h.eq_ignore_ascii_case(host))
}

pub fn read_bounded_body(
    method: &str,
    status: u16,
    headers: &Headers,
    chunks: impl IntoIterator<Item = Vec<u8>>,
    limit: usize,
) -> Result<Vec<u8>, &'static str> {
    let no_body = method.eq_ignore_ascii_case("HEAD") || matches!(status, 100..=199 | 204 | 304);
    if !no_body {
        let mut encodings = Vec::new();
        for (key, value) in headers {
            if key.eq_ignore_ascii_case("content-length")
                && value.trim().parse::<u64>().is_ok_and(|n| n > limit as u64)
            {
                return Err("declared body too large");
            }
            if key.eq_ignore_ascii_case("content-encoding") {
                encodings.extend(
                    value
                        .split(',')
                        .map(|v| v.trim().to_ascii_lowercase())
                        .filter(|v| !v.is_empty() && v != "identity"),
                );
            }
        }
        if encodings.len() > 1
            || encodings
                .iter()
                .any(|e| !matches!(e.as_str(), "gzip" | "x-gzip" | "deflate"))
        {
            return Err("unsupported content encoding");
        }
    }
    let mut result = Vec::new();
    for chunk in chunks {
        if chunk.len() > limit.saturating_sub(result.len()) {
            return Err("response too large");
        }
        result.extend(chunk);
    }
    Ok(result)
}

impl PluginHttp<'_> {
    pub fn request(&self, request: Request<'_>) -> Result<HttpResponse, &'static str> {
        self.services.ensure_active()?;
        let method = request.method.to_ascii_uppercase();
        if !permitted_url(request.url, self.allowed_hosts)
            || !matches!(
                method.as_str(),
                "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
            )
            || !request.timeout.is_finite()
            || request.timeout <= 0.0
            || (request.json.is_some() && request.content.is_some())
        {
            return Err("HTTP request refused");
        }
        let mut headers = Headers::new();
        for (key, value) in request.headers {
            let key = key.to_ascii_lowercase();
            if !matches!(
                key.as_str(),
                "accept"
                    | "accept-language"
                    | "content-type"
                    | "if-none-match"
                    | "if-modified-since"
            ) || value.contains(char::is_control)
                || headers.insert(key, value).is_some()
            {
                return Err("invalid HTTP header");
            }
        }
        headers.insert("accept-encoding".into(), "gzip, deflate".into());
        let limit = self.max_response_bytes;
        let wire_limit = limit.saturating_add(ENCODING_SLACK);
        let response = self.services.invoke(
            Service::Http,
            &json!({
                "method":method, "url":request.url, "headers":headers,
                "json":request.json, "content":request.content, "timeout":request.timeout,
                "follow_redirects":false, "public_only":true,
                "max_response_bytes":limit, "max_wire_bytes":wire_limit
            }),
        )?;
        let status = response["status"]
            .as_u64()
            .filter(|s| (100..=599).contains(s))
            .ok_or("invalid HTTP status")? as u16;
        let headers: Headers = serde_json::from_value(response["headers"].clone())
            .map_err(|_| "invalid HTTP headers")?;
        if headers.keys().any(|k| {
            k.eq_ignore_ascii_case("content-encoding")
                && !headers[k].eq_ignore_ascii_case("identity")
        }) && !matches!(status, 100..=199 | 204 | 304)
            && method != "HEAD"
            && (response["decoded"] != true
                || response["wire_bytes"]
                    .as_u64()
                    .is_none_or(|n| n > wire_limit as u64))
        {
            return Err("unverified compressed response");
        }
        let bytes = response["body"].as_array().ok_or("invalid response body")?;
        if bytes.len() > limit {
            return Err("response too large");
        }
        let decoded: Vec<u8> = bytes
            .iter()
            .map(|n| {
                n.as_u64()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or("invalid response byte")
            })
            .collect::<Result<_, _>>()?;
        let body = read_bounded_body(&method, status, &headers, [decoded], limit)?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_hosts_only() {
        let hosts = ["example.org".to_string()];
        assert!(permitted_url("https://example.org/page", &hosts));
        for url in [
            "https://example.org.invalid/",
            "https://user@example.org/",
            "https://example.org/?key=abc",
            "http://example.org/",
        ] {
            assert!(!permitted_url(url, &hosts));
        }
    }

    #[test]
    fn limits_cover_declarations_and_decoded_content() {
        let mut h = Headers::from([("Content-Length".into(), "500".into())]);
        assert!(read_bounded_body("GET", 200, &h, [], 4).is_err());
        assert!(read_bounded_body("HEAD", 200, &h, [], 4).is_ok());
        h.clear();
        assert!(read_bounded_body("GET", 200, &h, [vec![1; 3], vec![2; 2]], 4).is_err());
        h.insert("content-encoding".into(), "gzip, deflate".into());
        assert!(read_bounded_body("GET", 200, &h, [], 4).is_err());
    }
}
