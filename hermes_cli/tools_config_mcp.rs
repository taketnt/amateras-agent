//! MCP configuration edits are distinct from invocation approval.
use super::{
    mcp_config::normalize_mcp_tools_filter,
    mcp_picker::{tool_selection, PickerTool},
};
use crate::{
    approval::gate::Choice,
    tools::mcp::{
        models::ToolFilterPolicy,
        policy::{valid_identifier, McpPolicy},
    },
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[cfg(feature = "extended")]
#[path = "tools_config_mcp.patch.rs"]
mod patch;
#[cfg(not(feature = "extended"))]
use change_filter_original as change_filter;
#[cfg(feature = "extended")]
use patch::change_filter;

fn change_filter_original(filter: &mut Value, tool: &str, enable: bool) {
    let mut excluded = filter["exclude"].as_array().cloned().unwrap_or_default();
    if enable {
        excluded.retain(|item| item != tool);
    } else if !excluded.iter().any(|item| item == tool) {
        excluded.push(json!(tool));
    }
    filter["exclude"] = Value::Array(excluded);
}

pub fn mcp_preselected(filter: &Value, names: &[String]) -> BTreeSet<usize> {
    let policy = ToolFilterPolicy::from_raw(filter);
    names
        .iter()
        .enumerate()
        .filter_map(|(i, name)| policy.allows(name).then_some(i))
        .collect()
}

pub fn apply_mcp_checklist(
    server: &Value,
    tools: &[PickerTool],
    chosen: &BTreeSet<usize>,
) -> Result<(Value, Vec<String>), String> {
    normalize_mcp_tools_filter(&server["tools"])?;
    let filter = tool_selection(server, tools, chosen)?;
    let policy = ToolFilterPolicy::from_raw(&filter);
    let shadowed = chosen
        .iter()
        .map(|i| &tools[*i].name)
        .filter(|name| !policy.allows(name))
        .cloned()
        .collect();
    Ok((filter, shadowed))
}

pub fn apply_mcp_change(config: &mut Value, target: &str, enable: bool) -> Result<(), String> {
    let (server, tool) = target.split_once(':').ok_or("Expected server:tool")?;
    if !valid_identifier(server) || !valid_identifier(tool) {
        return Err("Invalid MCP target".into());
    }
    let entry = config
        .get_mut("mcp_servers")
        .and_then(|v| v.get_mut(server))
        .filter(|row| row.is_object())
        .ok_or("MCP server not configured")?;
    let mut filter = entry.get("tools").cloned().unwrap_or_else(|| json!({}));
    if !filter.is_object() {
        return Err("Invalid MCP tool configuration".into());
    }
    normalize_mcp_tools_filter(&filter)?;
    change_filter(&mut filter, tool, enable);
    if ToolFilterPolicy::from_raw(&filter).allows(tool) != enable {
        return Err("The include list or a wildcard prevents this selection".into());
    }
    entry["tools"] = filter;
    Ok(())
}

/// Build a fresh policy from the saved server revision. Visibility alone is never a grant.
pub fn configured_policy(
    config: &Value,
    session: &str,
    server: &str,
    names: &[String],
    prompt: impl FnMut(&str, &Value, bool) -> Choice + Send + 'static,
) -> Result<McpPolicy, &'static str> {
    let mut policy = McpPolicy::new(
        session,
        server,
        &config["mcp_servers"][server],
        &config["approvals"],
        prompt,
    )?;
    policy.register_tools(names)?;
    Ok(policy)
}

crate::hermes_cli::config::readers! {
    Config {
        mcp_servers,
    }
    ToolsCfg {
        include,
        exclude,
    }
    SrvCfg {
        tools,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    SrvCfg {
        tools || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ToolsCfg {
        include,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_mcp_servers insert ["mcp_servers"] => {},
        setdefault_plugins insert ["plugins"] => {},
    }
    Existing {
        pop_exclude remove ["exclude"] => null,
        pop_include remove ["include"] => null,
    }
    PluginsCfg {
        setdefault_mcp_tools insert ["mcp_tools"] => {},
    }
    ToolsCfg {
        pop_exclude remove ["exclude"] => null,
        pop_include remove ["include"] => null,
    }
}

crate::native::inputs::assign! {
    ToolsCfg {
        set_exclude ["exclude"],
        set_include ["include"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::context::ApprovalContext;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[test]
    fn wildcard_restrictions_are_reported_to_the_picker() {
        let server = json!({"tools":{"exclude":["write*"]}});
        let result = json!({"ok":true,"tools":[{"name":"write_file"},{"name":"view"}]});
        let tools = super::super::mcp_picker::load_server_tools(&server, &result).unwrap();
        let (_, shadowed) = apply_mcp_checklist(&server, &tools, &BTreeSet::from([0, 1])).unwrap();
        assert_eq!(shadowed, vec!["write_file"]);
    }

    #[test]
    fn exclude_glob_cannot_be_undone_by_a_literal() {
        let mut cfg = json!({"mcp_servers":{"s":{"tools":{"exclude":["write*"]}}}});
        let before = cfg.clone();
        assert!(apply_mcp_change(&mut cfg, "s:write_file", true).is_err());
        assert_eq!(cfg, before);
        apply_mcp_change(&mut cfg, "s:read", false).unwrap();
        assert!(mcp_preselected(
            &cfg["mcp_servers"]["s"]["tools"],
            &["read".into(), "write_file".into()]
        )
        .is_empty());
    }

    #[test]
    fn explicit_include_list_never_claims_a_false_success() {
        let mut cfg = json!({"mcp_servers":{"s":{"tools":{"include":["read","write"]}}}});
        let result = apply_mcp_change(&mut cfg, "s:write", false);
        assert_eq!(result.is_ok(), cfg!(feature = "extended"));
        let policy = ToolFilterPolicy::from_raw(&cfg["mcp_servers"]["s"]["tools"]);
        assert!(policy.allows("read"));
        assert_eq!(policy.allows("write"), !cfg!(feature = "extended"));
        assert!(!policy.allows("other"));
    }

    #[test]
    fn remembered_choice_is_specific_to_the_operation_and_arguments() {
        let cfg = json!({"mcp_servers":{"s":{"trust":"full"}},"approvals":{"tools":{
            "mcp__s__read":"allow","mcp__s__write":"ask","mcp__s__delete":"deny"
        }}});
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let names = ["read", "write", "delete"].map(String::from);
        let mut policy = configured_policy(&cfg, "session", "s", &names, move |_, _, _| {
            seen.fetch_add(1, Ordering::SeqCst);
            Choice::Session
        })
        .unwrap();
        let ctx = ApprovalContext {
            session_key: "session".into(),
            platform: "cli".into(),
            surface: "cli".into(),
            interactive: true,
            approver_present: true,
            ..Default::default()
        };
        policy.authorize(&ctx, "read", &json!({})).unwrap();
        assert!(policy.authorize(&ctx, "delete", &json!({})).is_err());
        assert_eq!(count.load(Ordering::SeqCst), 0);
        for id in [1, 1, 2] {
            policy.authorize(&ctx, "write", &json!({"id":id})).unwrap();
        }
        assert_eq!(count.load(Ordering::SeqCst), 2);
        policy.revoke("write", &json!({"id":1}), false).unwrap();
        policy.authorize(&ctx, "write", &json!({"id":1})).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 3);
    }
}
