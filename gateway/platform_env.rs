//! Parse host-supplied, non-secret platform options. Credentials are represented by presence only.
use super::platform_registry::{bundled_metadata, core_ships_platform};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub fn csv_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}
pub fn int_or(default: i64) -> impl Fn(&str) -> i64 {
    move |s| s.trim().parse().unwrap_or(default)
}
pub fn strip_slash(value: &str) -> &str {
    value.trim_end_matches('/')
}
pub fn strip_lower(value: &str) -> String {
    value.trim().to_lowercase()
}
pub fn mention_patterns(value: &str) -> Value {
    serde_json::from_str(value).unwrap_or_else(|_| json!(csv_list(&value.replace('\n', ","))))
}
pub fn csv_extras(extra: &mut Value, spec: &[(&str, &str)]) {
    if !extra.is_object() {
        return;
    }
    for (key, raw) in spec {
        let items = csv_list(raw);
        if !items.is_empty() {
            extra[*key] = json!(items);
        }
    }
}
pub type PublicEnv = BTreeMap<String, String>;
pub fn env_first<'a>(env: &'a PublicEnv, names: &[&str]) -> &'a str {
    names
        .iter()
        .filter_map(|n| env.get(*n))
        .find(|s| !s.is_empty())
        .map(String::as_str)
        .unwrap_or("")
}
#[derive(Clone, Copy)]
pub enum Parser {
    Raw,
    Integer,
    IntOr(i64),
    Lower,
    StripSlash,
    MentionPatterns,
    Csv,
}
pub struct EnvExtra<'a> {
    pub field: &'a str,
    pub variable: &'a str,
    pub parse: Parser,
    pub strip: bool,
}
pub fn env_extras(extra: &mut Value, env: &PublicEnv, spec: &[EnvExtra<'_>]) {
    if !extra.is_object() {
        return;
    }
    for item in spec {
        if !matches!(
            item.field,
            "bot_users"
                | "mention_patterns"
                | "require_mention"
                | "dm_policy"
                | "group_policy"
                | "allow_from"
                | "group_allow_from"
                | "allowed_users"
                | "allowed_chats"
                | "allow_bots"
                | "port"
                | "thread_replies"
                | "channel_ids"
                | "max_message_length"
        ) {
            continue;
        }
        let Some(raw) = env.get(item.variable) else {
            continue;
        };
        let value = if item.strip { raw.trim() } else { raw.as_str() };
        if value.is_empty() {
            continue;
        }
        extra[item.field] = match item.parse {
            Parser::Raw => json!(value),
            Parser::Integer => match value.trim().parse::<i64>() {
                Ok(n) => json!(n),
                Err(_) => continue,
            },
            Parser::IntOr(n) => json!(int_or(n)(value)),
            Parser::Lower => json!(strip_lower(value)),
            Parser::StripSlash => json!(strip_slash(value)),
            Parser::MentionPatterns => mention_patterns(value),
            Parser::Csv => json!(csv_list(value)),
        };
    }
}
pub fn env_home_channel(
    config: &mut Value,
    platform: &str,
    env: &PublicEnv,
    base: &str,
    strip: bool,
) {
    if !core_ships_platform(platform) || !config["platforms"][platform].is_object() {
        return;
    }
    let Some(raw) = env.get(base) else { return };
    let chat_id = if strip { raw.trim() } else { raw.as_str() };
    if chat_id.is_empty() {
        return;
    }
    let name = env
        .get(&format!("{base}_NAME"))
        .map(String::as_str)
        .unwrap_or("Home");
    let thread_id = env
        .get(&format!("{base}_THREAD_ID"))
        .filter(|s| !s.is_empty());
    config["platforms"][platform]["home_channel"] =
        json!({"platform":platform,"chat_id":chat_id,"name":name,"thread_id":thread_id});
}
pub fn env_reply_mode(config: &mut Value, platform: &str, env: &PublicEnv, key: &str) {
    if !core_ships_platform(platform) || !config.is_object() {
        return;
    }
    let Some(mode) = env.get(key).map(|s| s.to_ascii_lowercase()) else {
        return;
    };
    if !matches!(mode.as_str(), "off" | "first" | "all") {
        return;
    }
    if !config["platforms"].is_null() && !config["platforms"].is_object() {
        return;
    }
    if config["platforms"][platform].is_null() || config["platforms"][platform].is_object() {
        config["platforms"][platform]["reply_to_mode"] = json!(mode);
    }
}
pub fn bundled_authz(name: &str) -> Value {
    let mut out = json!({});
    if let Some(meta) = bundled_metadata(name) {
        for k in [
            "allowed_users_env",
            "allow_all_env",
            "allow_bots_env",
            "allowlist_suppresses_pairing",
            "group_allowed_chats_env",
            "own_policy_env",
        ] {
            if let Some(v) = meta.get(k) {
                out[k] = v.clone();
            }
        }
    }
    out
}
pub fn authz_field(name: &str, field: &str, entry: Option<&Value>) -> Option<Value> {
    if !core_ships_platform(name) {
        return None;
    }
    entry
        .and_then(|v| v.get(field))
        .filter(|v| !v.is_null() && *v != "")
        .cloned()
        .or_else(|| bundled_authz(name).get(field).cloned())
}
pub struct EnvCred {
    pub platform: String,
    pub required: Vec<Vec<String>>,
    pub home: Option<String>,
    pub home_strip: bool,
}
impl EnvCred {
    pub fn bundled(name: &str) -> Option<Self> {
        let meta = bundled_metadata(name)?;
        let required = meta["required_env"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|n| vec![n.into()])
            .collect();
        Some(Self {
            platform: meta["name"].as_str()?.into(),
            required,
            home: meta["cron_deliver_env_var"].as_str().map(str::to_string),
            home_strip: false,
        })
    }
    pub fn credentials_present(&self, present: &BTreeSet<String>) -> bool {
        !self.required.is_empty()
            && self
                .required
                .iter()
                .all(|group| group.iter().any(|n| present.contains(n)))
    }
    /// Returns a proposed configuration. The caller controls whether to apply or start it.
    pub fn proposal(
        &self,
        current: &Value,
        present: &BTreeSet<String>,
        env: &PublicEnv,
        extras: &[EnvExtra<'_>],
    ) -> Option<Value> {
        let name = self.platform.as_str();
        if !core_ships_platform(name) || !self.credentials_present(present) || !current.is_object()
        {
            return None;
        }
        if !current["platforms"].is_null() && !current["platforms"].is_object() {
            return None;
        }
        let row = &current["platforms"][name];
        if !row.is_null() && !row.is_object() {
            return None;
        }
        if row["enabled"] == false && row["extra"]["_enabled_explicit"] != false {
            return None;
        }
        let mut next = current.clone();
        next["platforms"][name]["enabled"] = json!(true);
        let row = &mut next["platforms"][name];
        if row["extra"].is_null() {
            row["extra"] = json!({});
        }
        if !row["extra"].is_object() {
            return None;
        }
        env_extras(&mut row["extra"], env, extras);
        if let Some(base) = &self.home {
            env_home_channel(&mut next, name, env, base, self.home_strip);
        }
        Some(next)
    }
}
