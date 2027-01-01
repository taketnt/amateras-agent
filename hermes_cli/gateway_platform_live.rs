//! Local notification after an authorized platform configuration change.
use crate::gateway::{
    control_socket::query_gateway_control_response,
    host_attach::{launched_by_other_tenant, HostGateway},
    platform_registry::core_ships_platform,
};
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(15);

fn selected(name: &str) -> bool {
    matches!(name, "slack" | "a2a" | "google_chat" | "teams" | "line") && core_ships_platform(name)
}

pub fn can_change_a_platform(key: &str) -> bool {
    if let Some((root, tail)) = key.split_once('.') {
        let mut path = tail.split('.');
        let first = path.next().unwrap_or_default();
        return match root {
            "platforms" => selected(first),
            "gateway" if first == "platforms" => path.next().is_some_and(selected),
            "gateway" => !first.is_empty(),
            _ => false,
        };
    }
    let name = key.to_ascii_uppercase();
    [
        "SLACK_",
        "A2A_",
        "TEAMS_",
        "MS_TEAMS_",
        "GOOGLE_CHAT_",
        "GOOGLECHAT_",
        "LINE_",
    ]
    .iter()
    .any(|prefix| name.starts_with(*prefix))
}

pub trait LocalControl {
    fn authorize(&self, home: &Path, verb: &str, plugin: Option<&str>) -> bool;
    fn serving(&self, profile: &str) -> Option<HostGateway>;
    fn multiplex_root(&self, profile: &str) -> Option<PathBuf>;
    fn exchange(
        &self,
        home: &Path,
        request: &[u8],
        timeout: Duration,
    ) -> io::Result<Option<Vec<u8>>>;
    fn notices(&self) -> Vec<String> {
        Vec::new()
    }
    fn unserved_note(&self, _key: &str, _answer: &Value, _home: &Path) -> Option<String> {
        None
    }
}

fn ask(
    host: &impl LocalControl,
    profile: &str,
    home: &Path,
    plugin: Option<&str>,
    timeout: Duration,
) -> Option<Value> {
    let home = home.canonicalize().ok()?;
    let mut params = json!({"home":home.to_str()?});
    let verb = match plugin {
        Some(name) if selected(name) => {
            params["plugin"] = json!(name);
            "reconcile-plugin-platforms"
        }
        Some(_) => return None,
        None => "reconcile-platforms",
    };
    if !host.authorize(&home, verb, plugin) {
        return None;
    }
    let same_tenant = |path: PathBuf| {
        path.canonicalize()
            .ok()
            .filter(|p| !launched_by_other_tenant(p, &home))
    };
    let gateway = host
        .serving(profile)
        .filter(|g| g.serves(profile))
        .and_then(|g| same_tenant(g.home))
        .or_else(|| {
            if profile == "default" {
                None
            } else {
                host.multiplex_root(profile).and_then(same_tenant)
            }
        })
        .unwrap_or_else(|| home.clone());
    if gateway != home && !host.authorize(&gateway, verb, plugin) {
        return None;
    }
    query_gateway_control_response(verb, &params, timeout, |bytes, budget| {
        host.exchange(&gateway, bytes, budget)
    })
    .0
}

pub fn reconcile_running_gateway_platforms(
    host: &impl LocalControl,
    profile: &str,
    home: &Path,
    timeout: Duration,
) -> Option<Value> {
    ask(host, profile, home, None, timeout)
}

pub fn reconcile_running_plugin_platforms(
    host: &impl LocalControl,
    profile: &str,
    home: &Path,
    plugin: &str,
    timeout: Duration,
) -> Option<Value> {
    ask(host, profile, home, Some(plugin), timeout)
}

fn names<'a>(answer: &'a Value, key: &str) -> Vec<&'a str> {
    answer[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|p| selected(p))
        .collect()
}

pub fn pending_note(answer: &Value) -> String {
    if answer["installing"] == true {
        return "  Running gateway is installing the plugin this platform needs; it starts the platform when the install finishes (amateras logs shows the outcome)".into();
    }
    let mut parts = Vec::new();
    for verb in ["starting", "restarting", "stopping"] {
        let list = names(answer, verb);
        if !list.is_empty() {
            parts.push(format!("{verb} {}", list.join(", ")));
        }
    }
    if parts.is_empty() {
        return "  Running gateway is still applying it; amateras logs shows the outcome".into();
    }
    let still = if parts.len() == 1 && parts[0].starts_with("starting") {
        "still connecting"
    } else {
        "still in progress"
    };
    format!("  Running gateway is {} ({still})", parts.join("; "))
}

pub fn live_note(answer: &Value) -> String {
    let mut down = names(answer, "started");
    down.extend(names(answer, "restarted"));
    down.retain(|name| answer["platforms"][*name] == "unavailable");
    let mut parts = Vec::new();
    for verb in ["started", "restarted", "stopped"] {
        let mut list = names(answer, verb);
        list.retain(|name| !down.contains(name));
        if !list.is_empty() {
            parts.push(format!("{verb} {}", list.join(", ")));
        }
    }
    let mut lines = Vec::new();
    if !parts.is_empty() {
        lines.push(format!(
            "  Running gateway applied it now: {}",
            parts.join("; ")
        ));
    }
    for name in down {
        let reason = answer["reasons"][name]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("see amateras logs");
        lines.push(format!(
            "  ⚠ Running gateway could not start {name}: {reason}"
        ));
    }
    lines.join("\n")
}

pub fn config_set_live_note(
    host: &impl LocalControl,
    key: &str,
    profile: &str,
    home: &Path,
) -> Option<String> {
    if !can_change_a_platform(key) {
        return None;
    }
    let answer = reconcile_running_gateway_platforms(host, profile, home, TIMEOUT)?;
    let mut lines: Vec<_> = host
        .notices()
        .into_iter()
        .map(|line| format!("  {line}"))
        .collect();
    if answer["reason"] == "config_unreadable" {
        lines.push(format!(
            "  ⚠ Running gateway did not apply it: {}",
            answer["error"].as_str().unwrap_or_default()
        ));
    } else if answer["pending"] == true {
        lines.push(pending_note(&answer));
    } else if answer["changed"] == true {
        lines.push(live_note(&answer));
    } else if lines.is_empty() {
        lines.extend(host.unserved_note(key, &answer, home));
    }
    lines.retain(|s| !s.is_empty());
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The authorized local writer captures the config value. No value is sent in the notification.
pub fn set_config_value_live(
    host: &impl LocalControl,
    key: &str,
    profile: &str,
    home: &Path,
    write: impl FnOnce() -> Result<(), String>,
) -> Result<Option<String>, String> {
    write()?;
    Ok(config_set_live_note(host, key, profile, home))
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        changed,
        error,
        installing,
        pending,
        platforms || {},
        reason,
        reasons || {},
        restarted,
        restarting,
        started,
        starting,
        stopped,
        stopping,
    }
}

crate::native::inputs::checks! {
    Answer {
        has_changed ["changed"] truthy,
        has_installing ["installing"] truthy,
        has_pending ["pending"] truthy,
        reason_is_config_unreadable ["reason"] eq => "config_unreadable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_keys_do_not_trigger_refresh() {
        for key in [
            "terminal.backend",
            "model",
            "platforms.telegram.token",
            "gateway.platforms.other",
        ] {
            assert!(!can_change_a_platform(key));
        }
        assert!(can_change_a_platform("SLACK_BOT_TOKEN"));
        assert!(can_change_a_platform("platforms.google_chat.enabled"));
    }

    #[test]
    fn unavailable_is_not_reported_as_started() {
        let result = json!({"started":["teams","line"],"platforms":{"line":"unavailable"},"reasons":{"line":"offline"}});
        let text = live_note(&result);
        assert!(text.contains("started teams\n"));
        assert!(text.contains("could not start line: offline"));
        assert!(pending_note(&json!({"starting":["teams"]})).contains("still connecting"));
    }
}
