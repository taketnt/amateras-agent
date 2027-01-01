//! Refresh frozen local settings with a generation-checked commit.
use super::session_policy::{
    decode, ensure_section, present_sections, restore_policy, sanitized, session_pinned,
    PolicyResult,
};
use crate::persistence::{
    authority::runtime::SessionRuntimeRepository,
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};

fn follow(target: &mut Value, live: &Value, key: &str) {
    if let Some(v) = live.get(key) {
        target[key] = v.clone();
    } else if let Some(obj) = target.as_object_mut() {
        obj.remove(key);
    }
}
fn names(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
pub(crate) fn terminal_uses_host_cwd(terminal: &Value) -> bool {
    let backend = terminal["TERMINAL_ENV"]
        .as_str()
        .unwrap_or("local")
        .trim()
        .to_ascii_lowercase();
    let mount = terminal["TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    backend == "local"
        || (backend == "docker" && matches!(mount.as_str(), "1" | "yes" | "on" | "true"))
}

pub fn refreshed_policy(
    old: &Value,
    profile: &Value,
    terminal: &Value,
    picked: &HashSet<String>,
    mcp_only: bool,
    selected: &BTreeSet<String>,
    enabled_servers: &BTreeSet<String>,
) -> PolicyResult<Value> {
    let mut policy = restore_policy(old)?;
    if policy["ignore_user_config"] == true {
        return Ok(old.clone());
    }
    let live = sanitized(&present_sections(profile));
    let mut config = decode(&policy, "config_json")?;
    let request = decode(&policy, "request_json")?;
    let mut tools = names(&policy["toolsets"]);
    let editor = !policy["editor_mcp_json"].is_null();
    if !mcp_only {
        let mut agent_keys = vec![];
        if request.get("max_turns").is_none() {
            agent_keys.push("max_turns");
            follow(&mut config, &live, "max_turns");
        }
        if !session_pinned(
            &config,
            "reasoning",
            request.get("reasoning").is_some() || picked.contains("reasoning"),
        ) {
            agent_keys.extend(["reasoning_effort", "reasoning_overrides"]);
        }
        if request.get("toolsets").is_none() && !editor {
            agent_keys.push("disabled_toolsets");
            follow(&mut config, &live, "platform_toolsets");
            tools = selected.clone();
        }
        let agent = ensure_section(&mut config, "agent")?;
        for k in agent_keys {
            follow(agent, &live["agent"], k);
        }
        follow(&mut config, &live, "checkpoints");
        if request["checkpoints"] == true {
            if !config["checkpoints"].is_object() {
                config["checkpoints"] = json!({});
            }
            config["checkpoints"]["enabled"] = json!(true);
        }
        let mut term = sanitized(terminal);
        if !term.is_object() {
            return Err("invalid_params");
        }
        if request["cwd_explicit"] == true
            || picked.contains("workspace")
            || terminal_uses_host_cwd(&term)
        {
            term["TERMINAL_CWD"] = policy["cwd"].clone();
        }
        policy["terminal_json"] = json!(term.to_string());
    }
    if !editor {
        let mut known = BTreeSet::new();
        for servers in [&config["mcp_servers"], &live["mcp_servers"]] {
            if let Some(m) = servers.as_object() {
                known.extend(m.keys().cloned());
            }
        }
        let mut requested = BTreeSet::new();
        for name in names(&request["toolsets"]) {
            let key = if known.contains(&name) {
                name.as_str()
            } else {
                name.strip_prefix("mcp-").unwrap_or(&name)
            };
            if known.contains(key) {
                requested.insert(key.to_string());
            }
        }
        follow(&mut config, &live, "mcp_servers");
        for name in &requested {
            if live["mcp_servers"].get(name.as_str()).is_none() {
                ensure_section(&mut config, "mcp_servers")?[name.as_str()] =
                    json!({"enabled":false});
            }
        }
        tools.retain(|name| {
            !known.contains(name) && !name.strip_prefix("mcp-").is_some_and(|s| known.contains(s))
        });
        for name in selected.intersection(enabled_servers) {
            if (requested.is_empty() || requested.contains(name))
                && live["mcp_servers"].get(name.as_str()).is_some()
            {
                tools.insert(name.clone());
            }
        }
    }
    policy["config_json"] = json!(config.to_string());
    policy["toolsets"] = json!(tools);
    Ok(policy)
}
pub fn commit_refresh(
    store: &dyn SessionRuntimeRepository,
    epoch: i64,
    sid: &str,
    generation: i64,
    old: &Value,
    refresh: impl FnOnce(&HashSet<String>) -> PolicyResult<Value>,
    publish: impl FnOnce(i64, &Value),
) -> Result<Option<i64>, PersistenceError> {
    let picked = store.policy_picks(sid)?;
    let new = refresh(&picked).map_err(AuthorityRefusal::new)?;
    if new == *old {
        return Ok(None);
    }
    let invalid = || AuthorityRefusal::new("invalid_params");
    let validated = restore_policy(&new).map_err(AuthorityRefusal::new)?;
    let next = store.commit_refreshed_policy(
        epoch,
        sid,
        old.as_object().ok_or_else(invalid)?,
        validated.as_object().ok_or_else(invalid)?,
        generation,
    )?;
    publish(next, &validated);
    Ok(Some(next))
}

crate::hermes_cli::config::readers! {
    Config {
        agent,
        checkpoints,
        mcp_servers,
    }
}

crate::native::inputs::fields! {
    Request {
        checkpoints,
        cwd_explicit,
        toolsets,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
    }
}

crate::native::inputs::required! {
    Config {
        mcp_servers,
    }
    Live {
        mcp_servers,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        agent ["agent"],
    }
    Live {
        mcp_servers ["mcp_servers"],
    }
    Picked {
        reasoning ["reasoning"],
        workspace ["workspace"],
    }
    Request {
        max_turns ["max_turns"],
        reasoning ["reasoning"],
        toolsets ["toolsets"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        checkpoints,
        mcp_servers,
    }
    Live {
        agent || {},
        mcp_servers,
    }
}

crate::native::inputs::edits! {
    Config {
        pop_mcp_servers remove ["mcp_servers"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_agent ["agent"],
        set_checkpoints ["checkpoints"],
        set_mcp_servers ["mcp_servers"],
    }
    Terminal {
        set_terminal_cwd ["TERMINAL_CWD"],
    }
}

crate::native::inputs::checks! {
    Request {
        checkpoints_is_true ["checkpoints"] eq => true,
        cwd_explicit_is_true ["cwd_explicit"] eq => true,
    }
}
