//! Resolve only a locally owned, isolated browser endpoint. No network discovery.
use super::supervisor_dialogs::{DialogPolicy, DEFAULT_DIALOG_TIMEOUT_S};
use serde_json::Value;
use std::collections::BTreeMap;
pub fn resolve_cdp_override(raw: &str, discovery: Option<&Value>) -> Option<String> {
    let (scheme, rest) = raw.trim().split_once("://")?;
    let (addr, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = addr.rsplit_once(':')?;
    if !matches!(scheme, "ws" | "wss" | "http" | "https")
        || !matches!(host, "127.0.0.1" | "[::1]" | "localhost")
        || port.parse::<u16>().ok()? == 0
    {
        return None;
    }
    if path.is_empty() || path == "json/version" {
        let ws = discovery?["webSocketDebuggerUrl"].as_str()?;
        let expected = if matches!(scheme, "wss" | "https") {
            "wss"
        } else {
            "ws"
        };
        if !ws.starts_with(&format!("{expected}://{addr}/devtools/browser/")) {
            return None;
        }
        return resolve_cdp_override(ws, None);
    }
    let id = path.strip_prefix("devtools/browser/")?;
    if !matches!(scheme, "ws" | "wss")
        || id.is_empty()
        || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return None;
    }
    Some(raw.trim().into())
}
#[derive(Default)]
pub struct LiveOverrides(BTreeMap<String, (u64, Option<String>)>);
impl LiveOverrides {
    pub fn set(
        &mut self,
        home: &str,
        url: Option<&str>,
        owned: impl FnOnce(&str, &str) -> bool,
    ) -> Option<u64> {
        if home.trim().is_empty() {
            return None;
        }
        let value = if let Some(raw) = url {
            let endpoint = resolve_cdp_override(raw, None)?;
            if !owned(home, &endpoint) {
                return None;
            }
            Some(endpoint)
        } else {
            None
        };
        let slot = self.0.entry(home.to_string()).or_default();
        *slot = (slot.0.checked_add(1)?, value);
        Some(slot.0)
    }
    /// Configuration only. Status must never resolve a discovery URL or
    /// start a browser. Environment and config are supplied for this home.
    pub fn configured<'a>(&'a self, home: &str, env: &'a str, config: &'a str) -> Option<&'a str> {
        [self.live(home).unwrap_or_default(), env, config]
            .into_iter()
            .map(str::trim)
            .find(|s| !s.is_empty())
    }
    pub fn generation(&self, home: &str) -> u64 {
        self.0.get(home).map_or(0, |p| p.0)
    }
    pub fn live(&self, home: &str) -> Option<&str> {
        self.0.get(home)?.1.as_deref()
    }
}
pub fn get_dialog_policy_config(config: &Value) -> (DialogPolicy, f64) {
    let cfg = &config["browser"];
    let timeout = &cfg["dialog_timeout_s"];
    let secs = timeout
        .as_f64()
        .or_else(|| timeout.as_str()?.parse().ok())
        .filter(|s| s.is_finite() && *s > 0.0);
    (
        cfg["dialog_policy"]
            .as_str()
            .and_then(DialogPolicy::parse)
            .unwrap_or_default(),
        secs.unwrap_or(DEFAULT_DIALOG_TIMEOUT_S as f64),
    )
}

crate::native::inputs::fields! {
    Payload {
        web_socket_debugger_url ["webSocketDebuggerUrl"] || "",
    }
}

crate::native::inputs::normalized! {
    Payload {
        web_socket_debugger_url_strip ["webSocketDebuggerUrl"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_discovered_endpoint_on_owned_listener() {
        let origin = "http://127.0.0.1:9222/json/version";
        let ws = "ws://127.0.0.1:9222/devtools/browser/b-1";
        let announce = serde_json::json!({"webSocketDebuggerUrl":ws});
        assert_eq!(
            resolve_cdp_override(origin, Some(&announce)).as_deref(),
            Some(ws)
        );
        assert!(resolve_cdp_override("http://127.0.0.1:9223", Some(&announce)).is_none());
        let mut live = LiveOverrides::default();
        assert_eq!(live.set("a", Some(ws), |_, _| true), Some(1));
        assert_eq!(live.set("b", Some(ws), |_, _| false), None);
        assert_eq!(live.generation("b"), 0);
        assert_eq!(live.live("a"), Some(ws));
        assert_eq!(live.set("a", None, |_, _| false), Some(2));
        assert!(live.live("a").is_none());
    }
}
