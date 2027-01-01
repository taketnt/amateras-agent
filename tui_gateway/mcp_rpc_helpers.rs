//! Profile-bound MCP RPC projections. The wire never receives the raw
//! configuration, diagnostic text, credentials, or discovery payload.
use crate::{
    hermes_cli::{
        mcp_config::{normalize_mcp_tools_filter, probe_or_live_mcp_server, ConfigHost},
        web_server_mcp::mcp_server_summary,
    },
    tools::mcp::{
        models::{canonical_digest, mcp_server_enabled},
        transport::sensitive_arguments,
    },
};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Forbidden,
    Unavailable,
    Invalid,
    Missing,
    Conflict,
    Rejected,
    Failed,
}
impl Failure {
    pub(super) fn public(self) -> (i32, &'static str) {
        match self {
            Self::Forbidden => (4001, "permission_denied"),
            Self::Unavailable => (-32601, "unknown_method"),
            Self::Invalid => (4063, "invalid_mcp_parameters"),
            Self::Missing => (4064, "mcp_server_not_found"),
            Self::Conflict => (4090, "mcp_server_conflict"),
            Self::Rejected => (4001, "mcp_change_rejected"),
            Self::Failed => (5024, "mcp_operation_failed"),
        }
    }
}
pub type Reply = Result<Value, Failure>;
pub(super) fn capability(method: &str) -> Option<&'static str> {
    match method {
        "mcp.catalog" | "mcp.servers.list" | "mcp.servers.status" => Some("session:read"),
        "mcp.servers.add"
        | "mcp.servers.remove"
        | "mcp.servers.set_api_key"
        | "mcp.servers.oauth.start"
        | "mcp.servers.oauth.callback"
        | "mcp.servers.oauth.poll"
        | "mcp.servers.oauth.cancel"
        | "mcp.servers.test" => Some("session:control"),
        _ => None,
    }
}

fn saved(h: &dyn ConfigHost, name: &str, item: &Value) -> Option<bool> {
    (item["auth"] == "oauth").then(|| item["url"].as_str().is_some_and(|u| h.oauth_saved(name, u)))
}
pub(super) fn summary(
    h: &dyn ConfigHost,
    name: &str,
    item: &Value,
    plugin: Option<&str>,
    description: Option<&str>,
) -> Value {
    let mut row = mcp_server_summary(name, item, plugin, description);
    let mut keys: Vec<_> = item["env"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .collect();
    keys.sort();
    row["env"] = json!(keys);
    row["oauth_tokens_present"] = json!(saved(h, name, item));
    if sensitive_arguments(&item["args"])
        || row["args"]
            .as_array()
            .is_some_and(|v| v.iter().any(|a| !a.is_string()))
    {
        row["args"] = json!(["***"]);
    }
    row["tools"] = json!(normalize_mcp_tools_filter(&item["tools"]).ok().flatten());
    row
}

/// A cache entry for the *same profile and configuration digest*. A missing
/// entry is not permission to start the transport.
#[derive(Default, Clone, Copy)]
pub enum RuntimeState {
    #[default]
    Configured,
    Connected(u32),
    Connecting,
    Failed {
        needs_auth: bool,
    },
    Lazy,
}

fn status(name: &str, cfg: &Value, plugin: Option<&str>, runtime: RuntimeState) -> Value {
    let (state, tools, needs_auth) = match runtime {
        RuntimeState::Connected(count) => ("connected", count, false),
        _ if !mcp_server_enabled(cfg) => ("disabled", 0, false),
        RuntimeState::Configured => ("configured", 0, false),
        RuntimeState::Connecting => ("connecting", 0, false),
        RuntimeState::Failed { needs_auth } => ("failed", 0, needs_auth),
        RuntimeState::Lazy => ("lazy", 0, false),
    };
    json!({"name":name,"transport":if cfg["url"].is_string(){"http"}else{"stdio"},
        "tools":tools,"connected":state=="connected","disabled":state=="disabled","status":state,
        "needs_auth":needs_auth,"source":if plugin.is_some(){"plugin"}else{"config"},"plugin":plugin})
}

pub(super) fn inventory(
    h: &impl super::methods_tools::McpOwner,
    servers: &Value,
    sources: &Value,
    descriptions: &Value,
    runtime: bool,
) -> Reply {
    let mut rows = Vec::new();
    for (name, item) in servers.as_object().ok_or(Failure::Failed)? {
        let digest = canonical_digest(item);
        if !h.authorized("get", name, &digest) {
            continue;
        }
        let plugin = sources[name].as_str();
        rows.push(if runtime {
            status(name, item, plugin, h.runtime_state(name, &digest))
        } else {
            summary(
                h,
                name,
                item,
                plugin,
                plugin.and_then(|_| descriptions[name].as_str()),
            )
        });
    }
    rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let mut result = json!({"servers":rows});
    if runtime {
        result["checked_at"] = json!(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Failure::Failed)?
            .as_millis() as u64);
    }
    Ok(result)
}

pub(super) fn test_server(
    h: &mut dyn ConfigHost,
    name: &str,
    item: &Value,
    refresh: bool,
) -> Value {
    match probe_or_live_mcp_server(h, name, item, refresh) {
        Ok(mut result) => {
            // Discovery only returns visible names and schema sizes. Do not
            // pass untrusted tool documentation to the client.
            if let Some(tools) = result["tools"].as_array_mut() {
                for tool in tools {
                    tool["description"] = json!("");
                }
            }
            result
        }
        Err(reason) => {
            let error = match reason.as_str() {
                "auth_required" | "connect_failed" | "config_invalid" | "server_start_failed" => {
                    reason.as_str()
                }
                _ => "probe_failed",
            };
            json!({"ok":false,"error":error,"tools":[],"oauth_needed":item["auth"]=="oauth","oauth_tokens_present":saved(h,name,item)})
        }
    }
}

pub(super) fn oauth_binding(
    actor: &crate::gateway::session_controls::AuthorityConnection,
    generation: u64,
    server: &str,
    item: &Value,
    plugin: Option<&str>,
) -> Result<super::mcp_oauth_sessions::Binding, Failure> {
    let resource = item["url"]
        .as_str()
        .and_then(|s| crate::tools::mcp::auth::storage::resource_key(s).ok())
        .filter(|s| s.starts_with("https://"))
        .ok_or(Failure::Rejected)?;
    if item.get("command").is_some()
        || (!item["auth"].is_null() && item["auth"] != "oauth" && item["auth"] != "none")
        || (!item["headers"].is_null()
            && !item["headers"]
                .as_object()
                .is_some_and(|m| m.is_empty() || item["auth"] == "oauth"))
    {
        return Err(Failure::Rejected);
    }
    Ok(super::mcp_oauth_sessions::Binding {
        subject: actor.subject().into(),
        profile: actor.profile().into(),
        generation,
        server: server.into(),
        config_digest: canonical_digest(item),
        resource,
        plugin: plugin.map(str::to_owned),
    })
}
