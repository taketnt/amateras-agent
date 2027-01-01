//! Remove only an owned, inactive local installation. Shared settings survive removal.
use super::plugins_cmd_install::{plugin_name, publish, snapshot_generation, PluginHost};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn identifiers(v: &Value) -> Result<BTreeSet<&str>, &'static str> {
    v.as_array()
        .ok_or("ownership inventory required")?
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 128
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                        && !matches!(*s, "." | "..")
                })
                .ok_or("invalid ownership key")
        })
        .collect()
}

pub fn removal_plan(snapshot: &Value, args: &Value) -> Result<Value, &'static str> {
    let generation = snapshot_generation(snapshot)?;
    let name = plugin_name(args)?;
    let row = &snapshot["installed"][name];
    if !matches!(
        row["class"].as_str(),
        Some("user" | "git" | "catalog" | "manual" | "link")
    ) || row["owned"] != true
        || row["running"] != false
        || row["ownership_complete"] != true
    {
        return Err("cannot remove unowned, active, or unverified plugin");
    }
    let linked = row["class"] == "link";
    let mut aliases = identifiers(&row["aliases"])?;
    aliases.insert(name);
    let remaining = identifiers(&row["remaining_keys"])?;
    aliases.retain(|k| !remaining.contains(k));
    let mut servers = BTreeSet::new();
    if !linked {
        let owners = snapshot["mcp_owners"]
            .as_object()
            .ok_or("missing MCP owners")?;
        for (server, owner) in owners {
            if owner.as_str().is_some_and(|id| aliases.contains(id)) {
                servers.insert(server.as_str());
            }
        }
        for key in identifiers(&row["portable_servers"])? {
            if !owners.contains_key(key) {
                servers.insert(key);
            }
        }
    }
    let exclusive = !linked && row["toolset_shared"] == false;
    Ok(
        json!({"action":"remove","generation":generation,"name":name,
        "link_only":linked,"forget_aliases":aliases,"forget_mcp_servers":servers,
        "forget_grants":!linked,"disable_exclusive_toolset":exclusive,"preserve_shared_settings":true}),
    )
}

pub fn cmd_remove(host: &mut dyn PluginHost, args: &Value) -> Result<Value, &'static str> {
    let plan = removal_plan(&host.snapshot()?, args)?;
    publish(host, args, &plan)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        cleared_memory_provider,
    }
}

crate::native::inputs::checks! {
    Result {
        has_cleared_memory_provider ["cleared_memory_provider"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_plugin_never_deletes_target_or_shared_settings() {
        let snapshot = json!({"generation":7,"installed":{"exa":{"class":"link","owned":true,
            "running":false,"ownership_complete":true,"aliases":["shared"],"remaining_keys":["shared"]}}});
        let p = removal_plan(&snapshot, &json!({"name":"exa"})).unwrap();
        assert_eq!(p["link_only"], true);
        assert_eq!(p["forget_aliases"], json!(["exa"]));
        assert_eq!(p["forget_grants"], false);
    }

    #[test]
    fn force_does_not_override_ownership() {
        assert!(removal_plan(
            &json!({"generation":1,"installed":{}}),
            &json!({"name":"exa","force":true})
        )
        .is_err());
    }
}
