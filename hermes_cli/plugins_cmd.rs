//! Explicit local plugin actions. Inventory comes from the host, never from command arguments.
use super::{
    plugin_dev::{doctor_plugin, resolve_plugin_path},
    plugin_sdk::manifest::ManifestHost,
    plugins_cmd_install::{
        adopted, cmd_install, plugin_name, publish, snapshot_generation, PluginHost,
    },
    plugins_cmd_remove::cmd_remove,
    plugins_cmd_update::cmd_update,
    plugins_cmd_update_all::cmd_update_all,
    plugins_updates::check_updates,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

fn selection(snapshot: &Value, args: &Value, enable: bool) -> Result<Value, &'static str> {
    let generation = snapshot_generation(snapshot)?;
    let name = plugin_name(args)?;
    let row = &snapshot["installed"][name];
    if !row.is_object() {
        return Err("plugin is not installed");
    }
    if enable
        && (row["revoked"] != false
            || row["verified"] != true
            || row["compatible"] != true
            || row["scan"] != "clean"
            || row["manifest"]["name"] != name)
    {
        return Err("plugin requires local verification");
    }
    if !enable && row["running"] != false {
        return Err("cannot disable a plugin in use");
    }
    let names = |key: &str| -> Result<BTreeSet<String>, &'static str> {
        snapshot[key]
            .as_array()
            .ok_or("missing plugin selection")?
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .ok_or("invalid selection entry")
            })
            .collect()
    };
    let mut on = names("enabled")?;
    let mut off = names("disabled")?;
    let key = row["key"].as_str().unwrap_or(name);
    if key != name
        && (!key.ends_with(format!("/{name}").as_str())
            || key.contains("..")
            || key.starts_with('/')
            || key.contains('\\')
            || key.split('/').count() != 2)
    {
        return Err("invalid plugin key");
    }
    for group in [&mut on, &mut off] {
        group.remove(key);
        group.remove(name);
    }
    if enable {
        on.insert(key.into());
    } else {
        off.insert(key.into());
    }
    Ok(
        json!({"action":if enable {"enable"} else {"disable"}, "generation":generation,"name":name,
        "key":key,"enabled":on,"disabled":off,"expected_revision":row["revision"],
        "grant_capabilities":false,"install_dependencies":false}),
    )
}

fn list(snapshot: &Value, args: &Value, single: bool) -> Result<Value, &'static str> {
    snapshot_generation(snapshot)?;
    let target = if single {
        Some(plugin_name(args)?)
    } else {
        None
    };
    let mut rows = Vec::new();
    for (name, row) in snapshot["installed"]
        .as_object()
        .ok_or("inventory unavailable")?
    {
        if !adopted(name) || target.is_some_and(|n| n != name.as_str()) {
            continue;
        }
        let id = row["key"].as_str().unwrap_or(name);
        let selected = |field: &str| {
            snapshot[field]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|s| s == id || s == name.as_str())
        };
        let enabled = selected("enabled") && !selected("disabled") && row["revoked"] == false;
        if args["enabled"] == true && !enabled {
            continue;
        }
        rows.push(
            json!({"name":name,"enabled":enabled,"pinned":row["pinned"]==true,
            "running":row["running"]==true,"revoked":row["revoked"]==true}),
        );
    }
    if single {
        rows.pop().ok_or("plugin not found")
    } else {
        Ok(Value::Array(rows))
    }
}

pub fn plugins_command(host: &mut dyn PluginHost, args: &Value) -> Result<Value, &'static str> {
    for key in [
        "yes",
        "force",
        "enable",
        "no_enable",
        "allow_removed",
        "install_deps",
        "yes_deps",
    ] {
        if args
            .get(key)
            .is_some_and(|v| !v.is_null() && !v.is_boolean())
        {
            return Err("invalid flag");
        }
    }
    if args["allow_removed"] == true || args["install_deps"] == true || args["yes_deps"] == true {
        return Err("recall bypass and package installation are unavailable");
    }
    match args["plugins_action"]
        .as_str()
        .ok_or("missing plugin action")?
    {
        "install" if args["enable"] == true => {
            Err("enable separately after reviewing the installed plugin")
        }
        "install" => cmd_install(host, args),
        "remove" | "rm" | "uninstall" => cmd_remove(host, args),
        "update" if args["name"].is_null() && args["identifier"].is_null() => {
            cmd_update_all(host, args)
        }
        "update" => cmd_update(host, args),
        "check" | "check-updates" => check_updates(host, args),
        "list" | "ls" => list(&host.snapshot()?, args, false),
        "show" | "info" => list(&host.snapshot()?, args, true),
        action @ ("enable" | "disable") => {
            let proposal = selection(&host.snapshot()?, args, action == "enable")?;
            publish(host, args, &proposal)
        }
        _ => Err("unsupported plugin action"),
    }
}

pub fn cmd_plugin_doctor(
    target: &Path,
    roots: &[PathBuf],
    host: &dyn ManifestHost,
) -> Result<Value, &'static str> {
    let path = resolve_plugin_path(target, roots).ok_or("no local plugin found")?;
    doctor_plugin(&path, host)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("LOCALAPPDATA", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Cfg {
        plugins,
    }
    PluginsCfg {
        disabled,
        entries,
        mcp_tools,
    }
    Config {
        plugins,
        memory,
    }
    MemoryCfg {
        provider,
    }
}

crate::native::failure::named! {
    PluginRunsProfile: ["PluginOperationError", "Exception"],
}

pub fn matches_bundled_default_on_kinds(value: &str) -> bool {
    matches!(value, "backend" | "platform" | "model-provider")
}

pub fn matches_manifest_names(value: &str) -> bool {
    matches!(value, "plugin.yaml" | "plugin.yml" | "plugin.json")
}

pub fn matches_github_browser_segments(value: &str) -> bool {
    matches!(
        value,
        "actions"
            | "blob"
            | "commit"
            | "commits"
            | "issues"
            | "pull"
            | "pulls"
            | "releases"
            | "tree"
            | "wiki"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        name,
    }
}

pub const DEFAULT_CLONE_TIMEOUT_SECONDS: usize = 300;
pub const MAX_CLONE_TIMEOUT_SECONDS: usize = 3600;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        description => "",
        requires_env || [],
    }
    MemoryCfg {
        provider || "",
    }
}

crate::native::inputs::required! {
    Current {
        auto_apply,
        check_hours,
    }
    Manifest {
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        plugins,
    }
    Config {
        memory,
    }
    Plugins {
        disabled,
        enabled,
    }
    PluginsCfg {
        disabled,
        entries,
        mcp_tools,
    }
}

crate::native::inputs::assign! {
    MemoryCfg {
        set_provider ["provider"] => "",
    }
    PluginsCfg {
        set_disabled ["disabled"],
    }
}

crate::native::inputs::normalized! {
    MemoryCfg {
        provider_strip ["provider"] trim true true => "",
    }
}

/// Resolve the host's inventory without guessing between categories. Exact keys
/// take priority over manifest names, leaf names and installation aliases.
pub fn find_plugin_entry<'a>(
    entries: &'a [Value],
    installs: &std::collections::BTreeMap<String, Value>,
    target: &str,
) -> Option<&'a Value> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    let mut best = None;
    let mut rank = usize::MAX;
    let mut ambiguous = false;
    for e in entries {
        let Some(name) = e["name"].as_str() else {
            continue;
        };
        let key = e["key"].as_str().unwrap_or(name);
        let score = if key == target {
            0
        } else if name == target {
            1
        } else if key.rsplit('/').next() == Some(target) {
            2
        } else if installs
            .get(key)
            .is_some_and(|i| i["catalog_name"] == target)
        {
            3
        } else {
            continue;
        };
        match score.cmp(&rank) {
            std::cmp::Ordering::Less => {
                best = Some(e);
                rank = score;
                ambiguous = false;
            }
            std::cmp::Ordering::Equal => ambiguous = true,
            std::cmp::Ordering::Greater => {}
        }
    }
    let entry = best?;
    let name = entry["name"].as_str()?;
    let key = entry["key"].as_str().unwrap_or(name);
    if ambiguous
        || !super::plugin_catalog::adopted(name)
        || !matches!(
            entry["source"].as_str(),
            Some("user" | "git" | "bundled" | "project" | "entrypoint")
        )
        || key
            .split('/')
            .any(|s| !super::plugin_catalog::valid_name(s))
        || entries
            .iter()
            .filter(|e| e["key"].as_str().or_else(|| e["name"].as_str()) == Some(key))
            .count()
            != 1
    {
        return None;
    }
    Some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switch_clears_conflicting_aliases_without_grants() {
        let snapshot = json!({"generation":1,"installed":{"exa":{"key":"web/exa","revoked":false,
            "verified":true,"compatible":true,"manifest":{"name":"exa"},"scan":"clean"}},
            "enabled":[],"disabled":["web/exa","exa","other"]});
        let result = selection(&snapshot, &json!({"name":"exa"}), true).unwrap();
        assert_eq!(result["enabled"], json!(["web/exa"]));
        assert_eq!(result["disabled"], json!(["other"]));
        assert_eq!(result["grant_capabilities"], false);
    }
    #[test]
    fn display_never_returns_raw_inventory() {
        let snapshot = json!({"generation":2,"installed":{"exa":{"token":"hidden","revoked":false}},
            "enabled":["exa"],"disabled":["exa"]});
        let shown = list(&snapshot, &json!({"name":"exa"}), true).unwrap();
        assert_eq!(shown["enabled"], false);
        assert!(shown.get("token").is_none());
    }
}
