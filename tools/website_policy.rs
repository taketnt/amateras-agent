//! Website policy for a single profile. The host supplies validated configuration and shared lists.
use crate::utils::urls::base_url_hostname;
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub struct WebsitePolicy {
    enabled: bool,
    rules: Vec<(String, String)>,
}
fn normalize_rule(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    let value = raw
        .split_once("://")
        .map_or(raw, |(_, v)| v)
        .split('/')
        .next()?
        .trim()
        .trim_end_matches('.')
        .to_lowercase();
    let host = value.strip_prefix("www.").unwrap_or(&value);
    (!host.is_empty()).then(|| host.to_owned())
}
pub fn load_website_blocklist(
    config: &Value,
    mut read: impl FnMut(&str) -> Option<String>,
) -> Result<WebsitePolicy, &'static str> {
    let invalid = "invalid website policy";
    if !config.is_object() || config.get("security").is_some_and(|s| !s.is_object()) {
        return Err(invalid);
    }
    let policy = &config["security"]["website_blocklist"];
    if config["security"].get("website_blocklist").is_some() && !policy.is_object() {
        return Err(invalid);
    }
    let enabled = match policy.get("enabled") {
        None => true,
        Some(v) => v.as_bool().ok_or(invalid)?,
    };
    let mut rules = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |raw: &str, source: &str| {
        if let Some(pattern) = normalize_rule(raw) {
            let item = (pattern, source.to_owned());
            if seen.insert(item.clone()) {
                rules.push(item)
            }
        }
    };
    if let Some(rows) = policy.get("domains") {
        for v in rows
            .as_array()
            .ok_or(invalid)?
            .iter()
            .filter_map(Value::as_str)
        {
            add(v, "config")
        }
    }
    if let Some(rows) = policy.get("shared_files") {
        for path in rows
            .as_array()
            .ok_or(invalid)?
            .iter()
            .filter_map(Value::as_str)
            .filter(|p| !p.trim().is_empty())
        {
            if let Some(body) = read(path) {
                for line in body
                    .trim_start_matches(char::from_u32(0xfeff).unwrap())
                    .lines()
                {
                    add(line, path)
                }
            }
        }
    }
    Ok(WebsitePolicy { enabled, rules })
}
impl WebsitePolicy {
    pub fn check_website_access(&self, url: &str) -> Option<Value> {
        if !self.enabled {
            return None;
        }
        let raw = if url.contains("://") {
            base_url_hostname(url)
        } else {
            base_url_hostname(&format!("https://{url}"))
        };
        let host = raw.trim_end_matches('.').to_lowercase();
        for (pattern, source) in &self.rules {
            let rule = pattern.strip_prefix("*.").unwrap_or(pattern);
            if (!pattern.starts_with("*.") && host == rule)
                || host
                    .strip_suffix(rule)
                    .is_some_and(|prefix| prefix.ends_with('.'))
            {
                return Some(
                    json!({"url":url,"host":host,"rule":pattern,"source":source,"message":format!("Blocked by website policy: '{host}' matched rule '{pattern}' from {source}")}),
                );
            }
        }
        None
    }
}

crate::hermes_cli::config::readers! {
    Config {
        security => {},
    }
}

crate::native::failure::named! {
    WebsitePolicyError: ["Exception"],
}

pub const CACHE_TTL_SECONDS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Policy {
        enabled,
        rules => [],
    }
    Rule {
        pattern => "",
        source => "config",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cached {
        enabled,
    }
    Config {
        security => {},
    }
    Security {
        website_blocklist => {},
    }
}

crate::native::inputs::checks! {
    Policy {
        has_enabled ["enabled"] truthy,
    }
}
