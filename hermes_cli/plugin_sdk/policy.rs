//! Owner-scoped SDK policy. Authorization remains with the generation-bound service host.
use super::{
    adapters::public_url,
    services::{Service, Services},
};
use crate::{
    tools::{mcp::policy::is_secret_argument_name, website_policy::WebsitePolicy},
    utils::url_safety::{
        http_url_syntax_error, normalize_url_for_request, resolve_http_target, PinnedTarget,
        Resolver, UrlPolicy,
    },
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, &'static str>;

pub const HOST_SETTINGS: &[&str] = &[
    "display.language",
    "terminal.backend",
    "terminal.cwd",
    "terminal.home_mode",
    "browser.cloud_provider",
    "browser.engine",
    "browser.headed",
    "browser.command_timeout",
    "browser.inactivity_timeout",
    "browser.allow_private_urls",
    "browser.auto_local_for_private_urls",
    "browser.use_real_profile",
    "browser.dialog_policy",
    "browser.dialog_timeout_s",
    "browser.restrict_evaluate",
    "browser.allow_unsafe_evaluate",
    "browser.snapshot_threshold",
    "web.backend",
    "web.search_backend",
    "web.extract_backend",
    "web.extract_char_limit",
    "web.keyless_fallback",
    "web.keyless_rescue",
    "web.cache_enabled",
    "web.cache_ttl_minutes",
    "gateway.trust_env",
    "gateway.max_inbound_media_bytes",
    "voice.silence_threshold",
    "voice.voice_chat_mode",
    "auxiliary.vision.provider",
    "auxiliary.vision.model",
    "auxiliary.vision.base_url",
    "auxiliary.vision.timeout",
    "auxiliary.vision.temperature",
];

fn bare_id(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or_default()
}

fn terminal_prefix(id: &str) -> String {
    bare_id(id).to_lowercase().replace('-', "_") + "_"
}

pub fn is_managed(key: &str, pins: &BTreeSet<String>) -> Result<bool> {
    if key.split('.').any(str::is_empty) {
        return Err("expected a dotted configuration key");
    }
    Ok(pins.iter().any(|pin| {
        key == pin || key.starts_with(&format!("{pin}.")) || pin.starts_with(&format!("{key}."))
    }))
}

/// Registry snapshot including disabled plugins and reserved host names.
#[derive(Default)]
pub struct Ownership {
    pub bundled: BTreeSet<String>,
    pub rivals: BTreeSet<String>,
    pub reserved_browser: BTreeSet<String>,
    pub reserved_terminal: BTreeSet<String>,
    pub platforms: BTreeMap<String, String>,
}

impl Ownership {
    fn rank(&self, plugin: &str) -> (bool, bool) {
        (self.bundled.contains(plugin), !plugin.contains('/'))
    }

    pub fn owns_setting(&self, plugin: &str, key: &str) -> bool {
        let name = bare_id(plugin);
        let parts: Vec<_> = key.split('.').collect();
        if name.is_empty()
            || parts
                .iter()
                .any(|p| p.is_empty() || is_secret_argument_name(p))
        {
            return false;
        }
        let rivals = self.rivals.iter().filter(|other| other.as_str() != plugin);
        match parts.as_slice() {
            ["browser", section, _]
                if *section == name && !self.reserved_browser.contains(name) =>
            {
                rivals
                    .filter(|s| bare_id(s) == name)
                    .all(|s| self.rank(plugin) > self.rank(s))
            }
            ["terminal", leaf] => {
                let prefix = terminal_prefix(plugin);
                if !leaf.starts_with(&prefix)
                    || *leaf == prefix
                    || self
                        .reserved_terminal
                        .iter()
                        .any(|k| k.starts_with(&prefix))
                {
                    return false;
                }
                rivals.map(|s| (s, terminal_prefix(s))).all(|(other, p)| {
                    if p == prefix {
                        self.rank(plugin) > self.rank(other)
                    } else {
                        !(p.starts_with(&prefix) && leaf.starts_with(&p))
                    }
                })
            }
            _ => false,
        }
    }

    pub fn host_setting(&self, plugin: &str, config: &Value, key: &str) -> Result<Value> {
        if !HOST_SETTINGS.contains(&key) && !self.owns_setting(plugin, key) {
            return Err("host setting is private");
        }
        let value = key.split('.').fold(config, |v, part| &v[part]);
        if key == "auxiliary.vision.base_url" {
            return Ok(json!(public_url(value)));
        }
        if value.is_object() || value.is_array() {
            return Ok(Value::Null);
        }
        Ok(value.clone())
    }
}

/// The caller supplies the same resolver and policy used for the subsequent request.
/// The pinned target prevents a second DNS lookup when opening a connection.
pub struct Navigation<'a> {
    pub websites: &'a WebsitePolicy,
    pub policy: &'a UrlPolicy,
    pub resolver: &'a dyn Resolver,
    pub contains_secret: &'a dyn Fn(&str) -> bool,
}

fn decoded(url: &str) -> Option<String> {
    let mut bytes = url.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

impl Navigation<'_> {
    fn validate(&self, raw: &str) -> Result<String> {
        if raw.len() > 65536 || http_url_syntax_error(raw).is_some() {
            return Err("invalid URL");
        }
        let url = normalize_url_for_request(raw);
        for s in [raw, url.as_str()] {
            if (self.contains_secret)(s)
                || (self.contains_secret)(&decoded(s).ok_or("invalid URL")?)
            {
                return Err("secrets are not permitted in URLs");
            }
        }
        Ok(url)
    }

    pub fn check_fetch(&self, raw: &str) -> Result<PinnedTarget> {
        let target = self.validate(raw)?;
        if self.websites.check_website_access(&target).is_some() {
            return Err("blocked by website policy");
        }
        resolve_http_target(&target, self.policy, self.resolver).map_err(|_| "blocked URL")
    }

    pub fn check_navigation(&self, raw: &str) -> Value {
        let mut answer = json!({"url":null,"error":null,"host":null,"rule":null,"source":null});
        match self.validate(raw) {
            Err(error) => answer["error"] = json!(error),
            Ok(url) => {
                if let Some(denied) = self.websites.check_website_access(&url) {
                    answer["error"] = denied["message"].clone();
                    for key in ["host", "rule", "source"] {
                        answer[key] = denied[key].clone();
                    }
                } else if resolve_http_target(&url, self.policy, self.resolver).is_err() {
                    answer["error"] = json!("blocked URL");
                } else {
                    answer["url"] = json!(url);
                }
            }
        }
        answer
    }
}

pub struct HostPolicy<'a>(pub Services<'a>);

impl HostPolicy<'_> {
    pub fn state_get(&self, key: &str, default: &Value) -> Result<Value> {
        self.0.invoke(
            Service::State,
            &json!({"operation":"get","key":key,"default":default}),
        )
    }

    pub fn state_set(&self, key: &str, value: &Value) -> Result<()> {
        self.0.invoke(
            Service::State,
            &json!({"operation":"set","key":key,"value":value}),
        )?;
        Ok(())
    }

    pub fn state_delete(&self, key: &str) -> Result<()> {
        self.0
            .invoke(Service::State, &json!({"operation":"delete","key":key}))?;
        Ok(())
    }

    pub fn get_config(&self, key: &str, default: &Value) -> Result<Value> {
        self.0.invoke(
            Service::Settings,
            &json!({"operation":"get","key":key,"default":default}),
        )
    }

    pub fn set_config(&self, key: &str, value: &Value) -> Result<()> {
        self.0.invoke(
            Service::Settings,
            &json!({"operation":"set","key":key,"value":value}),
        )?;
        Ok(())
    }

    pub fn platform_settings(&self, name: &str) -> Result<Value> {
        self.0.invoke(
            Service::Settings,
            &json!({"operation":"platform","name":name}),
        )
    }

    pub fn host_setting(&self, key: &str) -> Result<Value> {
        self.0.invoke(Service::HostSettings, &json!({"key":key}))
    }

    pub fn emit_event(&self, event: &str, payload: &Value) -> Result<bool> {
        if !payload.is_object() || event.trim().is_empty() {
            return Err("invalid event");
        }
        Ok(self
            .0
            .invoke(Service::Events, &json!({"event":event,"payload":payload}))?
            == true)
    }

    pub fn check_path(&self, path: &str, write: bool) -> Result<()> {
        let op = if write { "check_write" } else { "check_read" };
        let answer = self
            .0
            .invoke(Service::Policy, &json!({"operation":op,"path":path}))?;
        if !answer.is_null() {
            return Err("path denied");
        }
        Ok(())
    }

    pub fn redact_value(&self, value: &Value) -> Result<Value> {
        self.0.invoke(
            Service::Redaction,
            &json!({"operation":"redact_value","value":value}),
        )
    }
}

crate::hermes_cli::config::readers! {
    Config {
        plugins,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        platforms,
    }
    Row {
        revoked,
        state,
    }
}

crate::native::inputs::required! {
    Denied {
        host,
        message,
        rule,
        source,
    }
    Row {
        load_name,
        name,
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        plugins,
    }
    Plugins {
        disabled,
        enabled,
        entries,
    }
}

crate::native::inputs::assign! {
    Result {
        set_error ["error"],
        set_url ["url"],
    }
}

crate::native::inputs::checks! {
    Row {
        state_is_connected ["state"] eq => "connected",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_ownership_and_redaction() {
        let mut owner = Ownership::default();
        owner.rivals.insert("long-name".into());
        assert!(!owner.owns_setting("long", "terminal.long_name_arg"));
        assert!(owner.owns_setting("long", "terminal.long_arg"));
        let config = json!({"auxiliary":{"vision":{"base_url":"https://example.org/v1?x=1"}}});
        assert_eq!(
            owner
                .host_setting("long", &config, "auxiliary.vision.base_url")
                .unwrap(),
            "https://example.org/v1"
        );
        assert!(owner
            .host_setting("long", &config, "browser.cdp_url")
            .is_err());
        assert_eq!(decoded("a%20b").as_deref(), Some("a b"));
        assert!(decoded("%zz").is_none());
    }
}
