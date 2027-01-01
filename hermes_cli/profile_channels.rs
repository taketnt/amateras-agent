//! Local channel ownership and staged clone filtering.
use crate::gateway::platform_registry::{bundled_metadata, SUPPORTED};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn platform_ids() -> Vec<&'static str> {
    let mut ids: Vec<_> = SUPPORTED
        .into_iter()
        .filter(|id| *id != "api_server")
        .collect();
    ids.sort_unstable();
    ids
}

pub fn platform_for(key: &str) -> Option<&'static str> {
    if matches!(key, "GATEWAY_ALLOW_ALL_USERS" | "GATEWAY_ALLOWED_USERS") {
        return Some("gateway");
    }
    platform_ids().into_iter().find(|id| {
        let prefix = format!("{}_", id.to_ascii_uppercase());
        key.starts_with(&prefix)
            || bundled_metadata(id).is_some_and(|meta| {
                [
                    "required_env",
                    "env_enable_credentials",
                    "allowed_users_env",
                    "allow_all_env",
                    "cron_deliver_env_var",
                ]
                .iter()
                .any(|&k| {
                    meta[k] == key
                        || meta[k]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|v| v == key))
                })
            })
    })
}

fn key_of(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let line = line
        .strip_prefix("export")
        .filter(|s| s.starts_with(char::is_whitespace))
        .unwrap_or(line);
    let key = line.split_once('=')?.0.trim();
    (key.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then_some(key)
}

/// Only for an isolated staging file. Not a general secret scrubber.
pub fn strip_channel_env_file(text: &mut String) -> BTreeMap<String, Vec<String>> {
    let mut removed = BTreeMap::<String, Vec<String>>::new();
    let mut kept = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        if let Some((key, id)) = key_of(line).and_then(|k| platform_for(k).map(|id| (k, id))) {
            removed.entry(id.into()).or_default().push(key.into());
        } else {
            kept.push(line);
        }
    }
    if !removed.is_empty() {
        let trailing = !kept.is_empty() || text.ends_with('\n');
        *text = kept.join("\n");
        if trailing {
            text.push('\n');
        }
    }
    removed
}

pub fn strip_channel_config(raw: &mut Value) -> Vec<String> {
    let mut paths = Vec::new();
    for key in ["platforms", "multiplex_profiles", "profile_routes"]
        .into_iter()
        .chain(platform_ids())
    {
        if raw
            .as_object_mut()
            .and_then(|obj| obj.remove(key))
            .is_some()
        {
            paths.push(key.to_owned());
        }
        if raw
            .get_mut("gateway")
            .and_then(Value::as_object_mut)
            .and_then(|obj| obj.remove(key))
            .is_some()
        {
            paths.push(format!("gateway.{key}"));
        }
    }
    if !paths.is_empty() && raw["gateway"].as_object().is_some_and(|obj| obj.is_empty()) {
        if let Some(obj) = raw.as_object_mut() {
            obj.remove("gateway");
        }
    }
    paths
}

pub fn channel_state_entry(name: &str) -> bool {
    matches!(
        name,
        "platforms" | "pairing" | "gateway" | "channel_directory.json" | "channel_aliases.json"
    ) || platform_ids()
        .iter()
        .any(|id| name.starts_with(&format!("{id}_")))
}

pub fn channel_platforms_configured(env: &str, config: &Value) -> Vec<&'static str> {
    let mut found: BTreeSet<_> = env
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(key_of)
        .filter_map(platform_for)
        .filter(|id| *id != "gateway")
        .collect();
    for id in platform_ids() {
        if [config, &config["gateway"]]
            .iter()
            .any(|section| section.get(id).is_some() || section["platforms"].get(id).is_some())
        {
            found.insert(id);
        }
    }
    found.into_iter().collect()
}

pub fn clone_channels_refusal(source: &str, served: &[String], configured: &[&str]) -> bool {
    served.len() >= 2
        && served.iter().any(|name| name.eq_ignore_ascii_case(source))
        && configured
            .iter()
            .any(|id| bundled_metadata(id).is_none_or(|m| m["credential_exclusive"] != false))
}

fn token<'a>(cfg: &'a Value, id: &str) -> Option<&'a str> {
    [&cfg["gateway"], cfg].into_iter().find_map(|section| {
        let row = &section["platforms"][id];
        ["token", "api_key"]
            .into_iter()
            .find_map(|k| row[k].as_str().map(str::trim).filter(|s| !s.is_empty()))
    })
}

/// Only the platform names leave this comparison.
pub fn shared_channel_credentials(
    left: (&Value, &Value),
    right: (&Value, &Value),
) -> Vec<&'static str> {
    let mut shared = BTreeSet::new();
    for (key, value) in left.0.as_object().into_iter().flatten() {
        if ![
            "_TOKEN",
            "_SECRET",
            "_KEY",
            "_PASSWORD",
            "_APP_ID",
            "_CLIENT_ID",
            "_BOT_ID",
            "_ACCOUNT_SID",
            "_SERVICE_ACCOUNT_JSON",
            "_PROJECT_ID",
        ]
        .iter()
        .any(|s| key.ends_with(*s))
        {
            continue;
        }
        if let Some(id) = platform_for(key) {
            if value.as_str().is_some_and(|s| {
                !s.trim().is_empty()
                    && Some(s.trim()) == right.0[key.as_str()].as_str().map(str::trim)
            }) {
                shared.insert(id);
            }
        }
    }
    for id in platform_ids() {
        if token(left.1, id).is_some_and(|v| Some(v) == token(right.1, id)) {
            shared.insert(id);
        }
    }
    shared
        .into_iter()
        .filter(|id| bundled_metadata(id).is_none_or(|m| m["credential_exclusive"] != false))
        .collect()
}

pub const ORDERED_POLICY_MARKERS: &[&str] = &[
    "_ALLOWED_USERS",
    "_ALLOW_ALL_USERS",
    "_ALLOWED_CHATS",
    "_HOME_CHANNEL",
    "_HOME_ADDRESS",
];

crate::native::patterns::compiled!(
    ENV_LINE_PATTERN,
    r#"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*="#
);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        gateway,
        platforms,
    }
}

crate::native::inputs::required! {
    Block {
        enabled,
    }
    Raw {
        gateway,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Block {
        enabled ["enabled"],
    }
    Gateway {
        platforms ["platforms"],
    }
    Raw {
        platforms ["platforms"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Gateway {
        platforms,
    }
}

crate::native::inputs::edits! {
    Raw {
        pop_gateway remove ["gateway"],
    }
}

crate::native::inputs::assign! {
    Stripped {
        set_config ["config"],
        set_state ["state"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn filter_channels_and_owner_policy() {
        let mut env =
            String::from("\u{feff}export SLACK_BOT_TOKEN=x\nKEEP=ok\nGATEWAY_ALLOWED_USERS=all");
        assert_eq!(strip_channel_env_file(&mut env).len(), 2);
        assert_eq!(env, "KEEP=ok\n");
        let mut cfg =
            json!({"gateway":{"platforms":{"line":{}},"profile_routes":{}},"model":"local"});
        assert_eq!(channel_platforms_configured("", &cfg), ["line"]);
        assert_eq!(strip_channel_config(&mut cfg).len(), 2);
        assert_eq!(cfg, json!({"model":"local"}));
    }

    #[test]
    fn state_entries_are_scoped() {
        assert!(channel_state_entry("google_chat_cursor"));
        assert!(!channel_state_entry("slacker_notes"));
    }
}
