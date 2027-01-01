//! Snapshot and scoped LRU for local session capabilities. No plugin probes.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub fn grouped(tools: &Value, toolset: impl Fn(&str) -> Option<String>) -> Value {
    let mut out = json!({});
    for tool in tools.as_array().into_iter().flatten() {
        if let Some(name) = tool["function"]["name"].as_str() {
            let key = toolset(name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "other".into());
            let group = &mut out[key];
            if group.is_null() {
                *group = json!([]);
            }
            if let Some(names) = group.as_array_mut() {
                names.push(json!(name));
            }
        }
    }
    out
}

pub fn agent_inventory(agent: &Value, toolset: impl Fn(&str) -> Option<String>) -> Value {
    let mut out = json!({"provider":agent["provider"].as_str().unwrap_or(""),
        "tools":grouped(&agent["tools"],toolset),
        "system_prompt":agent["_cached_system_prompt"].as_str().unwrap_or("")});
    let length = &agent["context_compressor"]["context_length"];
    if length.as_u64().is_some_and(|n| n > 0) {
        out["context_length"] = length.clone();
    }
    out
}

pub fn session_inventory(
    view: &Value,
    metadata: &Value,
    toolset: impl Fn(&str) -> Option<String>,
) -> Value {
    let mut out = agent_inventory(view, toolset);
    let mut enabled: Vec<&str> = view["enabled_toolsets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    enabled.sort_unstable();
    out["enabled_toolsets"] = json!(enabled);
    let defaults = json!({"skills":{},"mcp_servers":[],"version":"","release_date":"",
        "update_behind":null,"update_command":"","branch":"","project":null,"tool_availability":{}});
    for (key, value) in defaults.as_object().into_iter().flatten() {
        out[key.as_str()] = metadata.get(key.as_str()).unwrap_or(value).clone();
    }
    out
}

pub fn inventory_cache_key(
    profile: &str,
    epoch: u64,
    cwd: &str,
    policy: &Value,
    agent: &Value,
    config_fingerprint: &str,
    mcp_signature: &Value,
) -> [u8; 32] {
    Sha256::digest(
        json!([
            profile,
            epoch,
            cwd,
            policy,
            agent,
            config_fingerprint,
            mcp_signature
        ])
        .to_string()
        .as_bytes(),
    )
    .into()
}

#[derive(Default)]
pub struct InventoryCache(VecDeque<([u8; 32], Instant, Value)>);
impl InventoryCache {
    pub fn get(&mut self, key: [u8; 32], reconnect: bool, now: Instant) -> Option<Value> {
        let i = self.0.iter().position(|entry| entry.0 == key)?;
        let entry = self.0.remove(i)?;
        let age = now.checked_duration_since(entry.1)?;
        if age > Duration::from_secs(300) {
            return None;
        }
        let hit = (reconnect || age <= Duration::from_secs(30)).then(|| entry.2.clone());
        self.0.push_back(entry);
        hit
    }
    pub fn put(&mut self, key: [u8; 32], now: Instant, info: Value) {
        self.0.retain(|v| v.0 != key);
        self.0.push_back((key, now, info));
        while self.0.len() > 32 {
            self.0.pop_front();
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Config {
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
        model_provider ["model", "provider"],
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        cwd,
        tool_count,
    }
}

pub const INVENTORY_CACHE_MAX: usize = 32;
pub const FRESH_INVENTORY_TTL_S: f64 = 30.0;
pub const RECONNECT_INVENTORY_TTL_S: f64 = 300.0;
pub const ANSWER_WITHOUT_INVENTORY_AFTER_S: f64 = 0.2;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
    }
    Section {
        provider,
    }
}

crate::native::inputs::required! {
    Skill {
        name,
    }
    Tool {
        function,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Enabled {
        all ["all"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Inventory {
        tools || {},
    }
    Skill {
        category || "general",
    }
}

crate::native::inputs::assign! {
    Fields {
        set_update_behind ["update_behind"],
        set_update_command ["update_command"],
    }
    Info {
        set_context_length ["context_length"],
        set_enabled_toolsets ["enabled_toolsets"],
        set_mcp_servers ["mcp_servers"],
        set_provider ["provider"],
        set_skills ["skills"],
        set_system_prompt ["system_prompt"],
        set_tool_availability ["tool_availability"],
        set_tool_count ["tool_count"],
        set_tools ["tools"],
        set_usage ["usage"],
    }
    Notices {
        set_tool_availability_warnings ["tool_availability_warnings"],
    }
}

crate::native::inputs::checks! {
    Info {
        tool_count_is_null ["tool_count"] eq => null,
    }
}
