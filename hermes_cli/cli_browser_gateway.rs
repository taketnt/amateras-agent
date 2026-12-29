//! Session-bound browser management. No process-global CDP override.
use crate::browser::session_cdp::resolve_cdp_override;
use serde_json::{json, Value};

pub const GATEWAY_ENV: &str = "AMATERAS_TUI_GATEWAY_URL";
pub const DEFAULT_BROWSER_CDP_URL: &str = "http://127.0.0.1:9222";

fn local_origin(raw: &str) -> Option<(String, u16, &str)> {
    if raw.contains(char::is_control)
        || raw.contains(char::is_whitespace)
        || raw.contains(['@', '\\'])
    {
        return None;
    }
    let (scheme, rest) = raw.split_once("://").unwrap_or(("http", raw));
    let scheme = scheme.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" | "ws" => 80,
        "https" | "wss" => 443,
        _ => return None,
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let authority = authority.to_ascii_lowercase();
    for host in ["localhost", "127.0.0.1", "[::1]"] {
        let Some(suffix) = authority.strip_prefix(host) else {
            continue;
        };
        let port = if suffix.is_empty() {
            default_port
        } else {
            let number = suffix.strip_prefix(':')?;
            if !number.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            number.parse::<u16>().ok().filter(|p| *p != 0)?
        };
        return Some((format!("{scheme}://{host}:{port}"), port, tail));
    }
    None
}

pub fn gateway_is_remote(raw: &str) -> bool {
    let value = raw.trim();
    !value.is_empty() && (!value.contains("://") || local_origin(value).is_none())
}

pub fn normalize_cdp_url(raw: &str) -> Option<(String, u16)> {
    let (origin, port, tail) = local_origin(raw.trim())?;
    if tail.starts_with("/devtools/browser/") {
        let endpoint = resolve_cdp_override(&format!("{origin}{tail}"), None)?;
        return Some((endpoint, port));
    }
    Some((origin, port))
}

pub trait BrowserHost {
    fn gateway_url(&self) -> &str;
    /// Authorize the action for the bound profile and verify the endpoint
    /// belongs to an isolated browser, never the user's regular profile.
    fn authorized(&self, params: &Value) -> bool;
    fn manage(&self, method: &str, params: &Value) -> Result<Value, &'static str>;
}

pub fn gateway_browser(
    host: &impl BrowserHost,
    session: &str,
    word: &str,
    rest: &str,
) -> Result<Vec<String>, &'static str> {
    if session.trim().is_empty() || !matches!(word, "status" | "connect" | "disconnect") {
        return Err("invalid browser management request");
    }
    if word != "status" && gateway_is_remote(host.gateway_url()) {
        return Err("browser changes require a local gateway");
    }
    let mut params = json!({"action":word,"session_id":session});
    if word == "connect" {
        let raw = if rest.is_empty() {
            DEFAULT_BROWSER_CDP_URL
        } else {
            rest
        };
        let (url, _) = normalize_cdp_url(raw).ok_or("invalid local browser endpoint")?;
        params["url"] = json!(url);
    }
    if !host.authorized(&params) {
        return Err("browser management refused");
    }
    let result = host.manage("browser.manage", &params)?;
    let mut lines: Vec<String> = result["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.contains(char::is_control))
        .map(|text| format!("   {text}"))
        .collect();
    match word {
        "disconnect" => lines.push("Browser disconnected. Using gateway defaults.".into()),
        _ if result["connected"] == true => {
            lines.push("Browser connected.".into());
            if let Some((url, _)) = result["url"].as_str().and_then(normalize_cdp_url) {
                let origin = url.split("/devtools/").next().unwrap_or_default();
                lines.push(format!("   Endpoint: {origin}"));
            }
        }
        "connect" => lines.push("Browser not connected.".into()),
        _ => lines
            .push("Using gateway defaults. Use /browser connect or /browser disconnect.".into()),
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_strict_loopback_origins_and_valid_browser_paths() {
        for value in [
            "wss://localhost.fake",
            "ws://other",
            "ws://user@localhost",
            "ws://127.0.0.1:0",
        ] {
            assert!(gateway_is_remote(value));
        }
        assert!(!gateway_is_remote("ws://[::1]:123/"));
        assert_eq!(
            normalize_cdp_url("localhost:9222/json/version"),
            Some(("http://localhost:9222".into(), 9222))
        );
        assert!(normalize_cdp_url("ws://localhost:9222/devtools/browser/abc-1").is_some());
        assert!(normalize_cdp_url("ws://localhost:9222/devtools/browser/abc?x=y").is_none());
        assert!(normalize_cdp_url("https://localhost:65536").is_none());
    }
}
