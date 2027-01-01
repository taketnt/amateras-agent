//! Explicit in-process activation of approved, pre-registered MCP endpoints.
use super::plugins_content::Content;
use crate::approval::context::ApprovalContext;
use crate::tools::mcp::{
    manager::MCPManager,
    policy::McpPolicy,
    schema::{sanitize_mcp_name_component, MCP_TOOL_NAME_PREFIX},
    transport::{valid_name, Endpoint, TransportHost},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn utility(name: &str) -> bool {
    [
        "_list_resources",
        "_read_resource",
        "_list_prompts",
        "_get_prompt",
        "_list_event_types",
        "_subscribe_event",
        "_unsubscribe_event",
    ]
    .iter()
    .any(|suffix| name.ends_with(*suffix))
}

/// Register the complete approved profile separately. Partial reconciliation would evict
/// unrelated live servers. A missing binding or policy never initiates a connection.
pub fn connect_plugin_mcp<H: TransportHost>(
    manager: &mut MCPManager<H>,
    home: &Path,
    ctx: &ApprovalContext,
    activation: &Value,
    configured: &Value,
    portable: &Value,
    policies: &mut BTreeMap<String, McpPolicy>,
) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for name in activation["deferred"]["mcp_servers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !seen.insert(name) {
            continue;
        }
        let mut connect = || -> Result<Vec<String>, &'static str> {
            if !home.is_absolute() || home != manager.home() || !valid_name(name) {
                return Err("permission denied");
            }
            let cfg = configured
                .get(name)
                .or_else(|| portable.get(name))
                .ok_or("no MCP configuration")?;
            Endpoint::parse(name, cfg)?;
            let policy = policies.get_mut(name).ok_or("permission denied")?;
            if policy.server() != name || !policy.matches_config(cfg) {
                return Err("policy mismatch");
            }
            manager
                .connect(policy, ctx)
                .map_err(|_| "the server did not connect")?;
            let mut tools = manager
                .discover(policy, ctx)
                .map_err(|_| "tool discovery failed")?;
            tools.retain(|tool| !utility(tool));
            if tools.is_empty() {
                return Err("the server did not connect");
            }
            Ok(tools)
        };
        rows.push(match connect() {
            Ok(tools) => json!({"name":name,"connected":true,"tools":tools}),
            Err(error) => json!({"name":name,"connected":false,"tools":[],"error":error}),
        });
    }
    rows
}

pub fn plugin_skills(plugin: &str, content: &Content) -> Vec<Value> {
    content.skills().iter().filter(|(_, entry)| entry["plugin_key"] == plugin)
        .map(|(name, entry)| json!({"name":name,"description":entry["description"].as_str().unwrap_or_default()}))
        .collect()
}

pub fn catalog_plugin_skill(
    written: &str,
    content: &Content,
    installed: &BTreeMap<String, PathBuf>,
    loaded: &BTreeMap<String, PathBuf>,
) -> Option<String> {
    let (catalog, bare) = written.split_once(':')?;
    let target = installed.get(catalog)?.canonicalize().ok()?;
    content.skills().iter().find_map(|(name, entry)| {
        let owner = entry["plugin_key"].as_str()?;
        (entry["bare_name"] == bare && loaded.get(owner)?.canonicalize().ok()? == target)
            .then(|| name.clone())
    })
}

fn rows<'a>(object: &'a Value, field: &str) -> &'a [Value] {
    object[field]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub fn live_notice(activation: &Value) -> String {
    let live = &activation["live_now"];
    let servers = rows(live, "mcp_servers");
    let skills = rows(live, "skills");
    if servers.is_empty() && skills.is_empty() {
        return String::new();
    }
    let name = activation["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| activation["key"].as_str())
        .unwrap_or_default();
    if !valid_name(name) {
        return String::new();
    }
    let mut lines = vec![format!("[System note: plugin {name} was installed and is live in this chat now (an Amateras note).")];
    for skill in skills {
        if let Some(id) = skill["name"].as_str().filter(|id| {
            id.split_once(':')
                .is_some_and(|(a, b)| valid_name(a) && valid_name(b))
        }) {
            lines.push(format!("- Skill {id}: load it with skill_view."));
        }
    }
    let mut connected = false;
    for server in servers {
        let Some(id) = server["name"].as_str().filter(|id| valid_name(id)) else {
            continue;
        };
        if server["connected"] == true {
            connected = true;
            let count = rows(server, "tools").len();
            let clean = sanitize_mcp_name_component(id);
            lines.push(format!(
                "- MCP server {id}: {count} tools, {MCP_TOOL_NAME_PREFIX}{clean}__*."
            ));
        } else {
            let reason = match server["error"].as_str() {
                Some(
                    v @ ("permission denied"
                    | "policy mismatch"
                    | "tool discovery failed"
                    | "no MCP configuration"
                    | "the server did not connect"),
                ) => v,
                _ => "unknown error",
            };
            lines.push(format!("- MCP server {id}: not connected ({reason})."));
        }
    }
    if lines.len() == 1 {
        return String::new();
    }
    if connected {
        lines.push("Its MCP tools are deferred: find them with tool_search, read one with tool_describe, run it with tool_call.".into());
    }
    let deferred = &activation["deferred"];
    let mut later = Vec::new();
    for (field, label) in [("tools", "plugin tools"), ("prompt", "prompt sections")] {
        let count = rows(deferred, field).len();
        if count > 0 {
            later.push(format!("{count} {label}"));
        }
    }
    if !later.is_empty() {
        lines.push(format!("Next session: {}.", later.join(", ")));
    }
    lines.join("\n") + "]"
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        bare_name,
        description || "",
        error,
        name,
    }
}

crate::native::inputs::required! {
    Deferred {
        prompt,
        tools,
    }
    Server {
        name,
        tools,
    }
    Skill {
        name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Activation {
        name_or_key ["name", "key"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Activation {
        deferred || {},
        key,
        live_now || {},
        name,
    }
    Deferred {
        prompt,
        tools,
    }
    Entry {
        plugin_key,
    }
    Live {
        mcp_servers || [],
        skills || [],
    }
    Server {
        connected,
        error || "unknown error",
    }
}

crate::native::inputs::assign! {
    Row {
        set_error ["error"],
    }
}

crate::native::inputs::checks! {
    Server {
        has_connected ["connected"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_names_only_no_raw_errors() {
        let activation = json!({"key":"demo","live_now":{"mcp_servers":[
            {"name":"srv","connected":true,"tools":["secret_name"]},
            {"name":"bad","connected":false,"error":"sensitive detail"}]}});
        let note = live_notice(&activation);
        assert!(note.contains("1 tools, mcp__srv__*"));
        assert!(!note.contains("secret_name"));
        assert!(!note.contains("sensitive detail"));
    }

    #[test]
    fn empty_and_resource_only() {
        assert_eq!(live_notice(&json!({})), "");
        assert!(utility("mcp__x__list_resources"));
        assert!(!utility("mcp__x__search"));
    }
}
