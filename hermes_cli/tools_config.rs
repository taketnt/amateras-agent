//! Local toolset selection. The caller must authorize the exact proposed change
//! and recheck the profile revision under its write lock.
use super::{
    platforms::adopted, tools_config_mcp::apply_mcp_change,
    toolset_scope::toolset_allowed_for_platform, toolset_validation::parse_platform_toolsets_value,
};
use crate::tools::{
    registry::Names,
    toolsets::{ToolSelectionKey, Toolsets},
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub fn parse_enabled_flag(value: &Value, default: bool) -> bool {
    match value {
        Value::Bool(v) => *v,
        Value::Number(n) if n.is_i64() || n.is_u64() => n.as_i64() != Some(0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => true,
            "false" | "0" | "no" | "off" => false,
            _ => default,
        },
        _ => default,
    }
}

pub fn platform_toolsets_explicitly_saved(config: &Value, platform: &str) -> bool {
    parse_platform_toolsets_value(&config["platform_toolsets"][platform]).is_some()
}

pub fn provider_env_ready(row: &Value, present: impl Fn(&str) -> bool) -> bool {
    let Some(vars) = row.get("env_vars") else {
        return true;
    };
    vars.as_array().is_some_and(|items| {
        items.iter().all(|var| {
            var["key"]
                .as_str()
                .into_iter()
                .chain(
                    var["aliases"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str),
                )
                .any(|key| !key.is_empty() && present(key))
        })
    })
}

pub struct Catalog<'a> {
    pub groups: &'a Toolsets,
    pub builtin: Names,
    pub plugins: Names,
}

impl Catalog<'_> {
    fn removed(&self, entry: &str, platform: &str) -> Names {
        let mut key = ToolSelectionKey {
            enabled: Some(Names::from([entry.into()])),
            disabled: Names::new(),
        };
        let before = self.groups.select_tool_names(&key, platform);
        key.disabled.insert(entry.into());
        let kept = self.groups.select_tool_names(&key, platform);
        before.difference(&kept).cloned().collect()
    }

    pub fn partially_stripped(
        &self,
        config: &Value,
        platform: &str,
        enabled: &Names,
    ) -> BTreeMap<String, Names> {
        let disabled = self.groups.for_platform(config, platform, false).disabled;
        let removed: Names = disabled
            .iter()
            .flat_map(|e| self.removed(e, platform))
            .collect();
        enabled
            .iter()
            .filter_map(|name| {
                let tools = self.groups.resolve_toolset(name);
                let lost: Names = tools.intersection(&removed).cloned().collect();
                (!lost.is_empty()).then(|| (name.clone(), lost))
            })
            .collect()
    }

    fn configurable(&self, name: &str, platform: &str) -> bool {
        (self.builtin.contains(name) || self.plugins.contains(name))
            && name != "context_engine"
            && toolset_allowed_for_platform(name, platform)
            && self
                .groups
                .get_toolset(name)
                .is_some_and(|g| g.platforms.is_empty() || g.platforms.contains(platform))
    }

    /// Replace the CLI checklist while retaining unrelated user-defined
    /// entries. An empty checklist restores platform defaults.
    pub fn replace_cli(&self, config: &Value, wanted: &Names) -> Result<Value, String> {
        if !config.is_object()
            || (!config["platform_toolsets"].is_null() && !config["platform_toolsets"].is_object())
        {
            return Err("Invalid platform settings".into());
        }
        if wanted.is_empty() {
            let mut next = config.clone();
            if let Some(obj) = next
                .get_mut("platform_toolsets")
                .and_then(Value::as_object_mut)
            {
                obj.remove("cli");
            }
            return Ok(next);
        }
        if wanted
            .iter()
            .any(|name| name.contains(':') || !self.configurable(name, "cli"))
        {
            return Err("Unknown or restricted toolset".into());
        }
        let old = &config["platform_toolsets"]["cli"];
        let mut keep = Names::new();
        if !old.is_null() {
            if old
                .as_array()
                .is_some_and(|a| a.iter().any(|v| !v.is_string()))
            {
                return Err("Invalid saved toolsets".into());
            }
            for key in parse_platform_toolsets_value(old).ok_or("Invalid saved toolsets")? {
                if !self.builtin.contains(&key)
                    && !self.plugins.contains(&key)
                    && key != "no_mcp"
                    && key != "amateras-cli"
                    && !self
                        .groups
                        .get_toolset(&key)
                        .is_some_and(|g| g.bundle && key.starts_with("amateras-"))
                {
                    keep.insert(key);
                }
            }
        }
        let mut base = config.clone();
        for section in [
            "known_plugin_toolsets",
            "known_builtin_toolsets",
            "platform_toolsets",
        ] {
            if base.get(section).is_some_and(Value::is_null) {
                base[section] = json!({});
            }
        }
        base["platform_toolsets"]["cli"] = json!(keep);
        self.propose(
            &base,
            "cli",
            &wanted.iter().cloned().collect::<Vec<_>>(),
            true,
        )
    }

    pub fn propose(
        &self,
        config: &Value,
        platform: &str,
        targets: &[String],
        enable: bool,
    ) -> Result<Value, String> {
        if !config.is_object()
            || !(matches!(platform, "cli" | "api_server" | "cron") || adopted(platform))
        {
            return Err("Invalid configuration or platform".into());
        }
        let mut next = config.clone();
        let mut groups = Names::new();
        for name in targets {
            if name.contains(':') {
                apply_mcp_change(&mut next, name, enable)?;
            } else if self.configurable(name, platform) {
                groups.insert(name.clone());
            } else {
                return Err("Unknown or restricted toolset".into());
            }
        }
        if groups.is_empty() {
            return Ok(next);
        }
        for key in [
            "platform_toolsets",
            "known_plugin_toolsets",
            "known_builtin_toolsets",
        ] {
            if next.get(key).is_some_and(|v| !v.is_object()) {
                return Err(format!("Invalid {key} section"));
            }
        }
        let raw = &config["platform_toolsets"][platform];
        let suffix = match platform {
            "api_server" => "api-server",
            "google_chat" => "google-chat",
            p => p,
        };
        let bundle = format!("amateras-{suffix}");
        let mut saved: Names = if raw.is_null() {
            Names::from([bundle.clone()])
        } else {
            if raw
                .as_array()
                .is_some_and(|a| a.iter().any(|v| !v.is_string()))
            {
                return Err("Invalid saved toolset".into());
            }
            parse_platform_toolsets_value(raw)
                .ok_or("Invalid saved toolsets")?
                .into_iter()
                .collect()
        };
        if saved.remove(&bundle) {
            let defaults = self.groups.resolve_toolset(&bundle);
            for name in &self.builtin {
                let tools = self.groups.resolve_toolset(name);
                if !tools.is_empty()
                    && tools.is_subset(&defaults)
                    && toolset_allowed_for_platform(name, platform)
                {
                    saved.insert(name.clone());
                }
            }
        }
        if enable {
            saved.extend(groups.clone());
        } else {
            saved.retain(|s| !groups.contains(s));
        }
        next["platform_toolsets"][platform] = json!(saved);
        next["known_builtin_toolsets"][platform] = json!(self.builtin);
        if !self.plugins.is_empty() {
            next["known_plugin_toolsets"][platform] = json!(self.plugins);
        }
        if enable && !config["agent"]["disabled_toolsets"].is_null() {
            let raw = &config["agent"]["disabled_toolsets"];
            if !raw.is_string()
                && !raw
                    .as_array()
                    .is_some_and(|v| v.iter().all(Value::is_string))
            {
                return Err("Invalid disabled toolsets".into());
            }
            let disabled: Vec<String> = if let Some(s) = raw.as_str() {
                s.split(',').map(|v| v.trim().to_owned()).collect()
            } else {
                serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?
            };
            let covered: Names = groups
                .iter()
                .flat_map(|g| self.groups.resolve_toolset(g))
                .collect();
            let remaining: Vec<_> = disabled
                .iter()
                .filter(|name| {
                    let tools = self.removed(name, platform);
                    !groups.contains(*name) && (tools.is_empty() || !tools.is_subset(&covered))
                })
                .collect();
            if remaining.len() != disabled.len() {
                next["agent"]["disabled_toolsets"] = json!(remaining);
            }
        }
        Ok(next)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        platform_toolsets,
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
        agent,
        mcp_servers,
    }
    AgentCfg {
        disabled_toolsets,
    }
}

pub fn matches_config_only_toolsets(value: &str) -> bool {
    matches!(value, "stt")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        optional,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        mcp_servers || {},
        platform_toolsets || {},
    }
    Provider {
        post_setup,
        web_backend,
    }
}

crate::native::inputs::required! {
    AgentCfg {
        disabled_toolsets,
    }
    Config {
        platform_toolsets,
    }
    Entry {
        key,
    }
    Pinfo {
        label,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        disabled_toolsets,
    }
    Shared {
        enabled,
        send,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_platform_toolsets insert ["platform_toolsets"] => {},
    }
}

crate::native::inputs::assign! {
    AgentCfg {
        set_disabled_toolsets ["disabled_toolsets"],
    }
    Row {
        set_badge ["badge"],
        set_env_vars ["env_vars"],
        set_tag ["tag"],
    }
}

crate::native::inputs::checks! {
    Provider {
        has_env_vars ["env_vars"] truthy,
    }
    Shared {
        enabled_is_true ["enabled"] eq => true,
        send_is_true ["send"] eq => true,
    }
}

/// An edit contains only the affected leaves and public tool names. It does
/// not carry the complete profile, server commands, or connection settings.
pub struct ToolEdit {
    pub patch: super::config_store::ConfigPatch,
    pub changed: Vec<String>,
    pub unknown: Vec<String>,
    pub missing_servers: Names,
    pub enabled_toolsets: Names,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    InvalidTargets,
    PluginServer,
    InvalidConfiguration,
    Locked,
}

impl Catalog<'_> {
    /// Plan a single profile write. Unknown groups and missing servers are
    /// reported alongside accepted targets, in the order of the request.
    pub fn plan_cli(
        &self,
        config: &Value,
        targets: &[String],
        enable: bool,
        plugin_servers: &Names,
        locks: &[&str],
    ) -> Result<ToolEdit, EditError> {
        use super::config_store::ConfigPatch;
        use crate::tools::mcp::policy::valid_identifier;
        use EditError::*;
        let mut changed = Vec::new();
        let mut unknown = Vec::new();
        let mut missing_servers = Names::new();
        let mut servers = Names::new();
        for name in targets.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if let Some((server, tool)) = name.split_once(':') {
                if !valid_identifier(server) || !valid_identifier(tool) {
                    return Err(InvalidTargets);
                }
                if plugin_servers.contains(server) {
                    return Err(PluginServer);
                }
                if config.get("mcp_servers").is_some_and(|v| !v.is_object()) {
                    return Err(InvalidConfiguration);
                }
                if config["mcp_servers"].get(server).is_none() {
                    missing_servers.insert(server.into());
                    continue;
                }
                servers.insert(server.into());
            } else if !self.configurable(name, "cli") {
                unknown.push(name.into());
                continue;
            }
            changed.push(name.into())
        }
        if changed.is_empty() && unknown.is_empty() && missing_servers.is_empty() {
            return Err(InvalidTargets);
        }
        let next = self
            .propose(config, "cli", &changed, enable)
            .map_err(|_| InvalidConfiguration)?;
        let mut patch = ConfigPatch::default();
        for (section, key) in [
            ("platform_toolsets", "cli"),
            ("known_builtin_toolsets", "cli"),
            ("known_plugin_toolsets", "cli"),
            ("agent", "disabled_toolsets"),
        ] {
            if config[section][key] != next[section][key] {
                patch
                    .set
                    .insert(format!("{section}.{key}"), next[section][key].clone());
            }
        }
        for server in servers {
            let old = &config["mcp_servers"][&server]["tools"];
            let new = &next["mcp_servers"][&server]["tools"];
            for key in ["include", "exclude"] {
                if old[key] != new[key] {
                    patch.set.insert(
                        format!("mcp_servers.{server}.tools.{key}"),
                        new[key].clone(),
                    );
                }
            }
        }
        // A dotted legacy key must not redirect the patch to another server.
        if patch.apply(config, locks).map_err(|_| Locked)? != next {
            return Err(InvalidConfiguration);
        }
        let enabled_toolsets = self
            .groups
            .for_platform(&next, "cli", false)
            .enabled
            .unwrap_or_default();
        Ok(ToolEdit {
            patch,
            changed,
            unknown,
            missing_servers,
            enabled_toolsets,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_unknown_groups_and_remove_only_covered_disables() {
        let groups = Toolsets::builtin();
        let cat = Catalog {
            groups: &groups,
            builtin: Names::from(["web".into()]),
            plugins: Names::new(),
        };
        let cfg = json!({"platform_toolsets":{"cli":["later","web","no_mcp"]},"agent":{"disabled_toolsets":["search","file"]}});
        assert_eq!(
            cat.partially_stripped(&cfg, "cli", &cat.builtin)["web"],
            Names::from(["web_search".into()])
        );
        let next = cat.propose(&cfg, "cli", &["web".into()], true).unwrap();
        assert_eq!(next["agent"]["disabled_toolsets"], json!(["file"]));
        assert_eq!(
            next["platform_toolsets"]["cli"],
            json!(["later", "no_mcp", "web"])
        );
    }

    #[test]
    fn malformed_batch_is_not_saved() {
        let groups = Toolsets::builtin();
        let cat = Catalog {
            groups: &groups,
            builtin: Names::new(),
            plugins: Names::new(),
        };
        let cfg = json!({"mcp_servers":{"one":{}}});
        assert!(cat
            .propose(
                &cfg,
                "cli",
                &["one:get".into(), "missing:get".into()],
                false
            )
            .is_err());
        assert!(cfg["mcp_servers"]["one"].get("tools").is_none());
    }
}
