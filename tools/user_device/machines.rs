//! Offline, profile-local machine inventory. Authentication material stays in the host.
use super::descriptor::clean;
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub label: String,
    pub description: String,
    pub facts: Value,
    host: String,
    user: String,
    port: u16,
}
fn row(v: &Value) -> Option<Machine> {
    if v["kind"] != "ssh" || v["agentExec"] != true {
        return None;
    }
    let id = v["id"].as_str()?.trim();
    let host = v["host"].as_str()?.trim();
    let user = v["user"].as_str().unwrap_or_default().trim();
    if id.is_empty()
        || matches!(id, "agent" | "user")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        || host.is_empty()
        || host.starts_with('-')
        || user.starts_with('-')
        || !(host.parse::<std::net::IpAddr>().is_ok()
            || host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c)))
        || !user
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return None;
    }
    let port = match &v["port"] {
        Value::Null => 22,
        Value::String(s) => s.parse::<u16>().ok()?,
        n => u16::try_from(n.as_u64()?).ok()?,
    };
    if port == 0 {
        return None;
    }
    let label = clean(v["label"].as_str().unwrap_or_default(), 128);
    let mut facts = json!({});
    for key in ["os", "arch", "cpu"] {
        if let Some(text) = v["facts"][key].as_str() {
            facts[key] = json!(clean(text, 128));
        }
    }
    for key in ["cores", "memory_gb"] {
        if let Some(n) = v["facts"][key].as_u64().filter(|n| *n > 0 && *n < 1 << 31) {
            facts[key] = json!(n);
        }
    }
    if let Some(list) = v["facts"]["gpus"].as_array() {
        facts["gpus"] = json!(list
            .iter()
            .take(16)
            .filter_map(Value::as_str)
            .map(|s| clean(s, 128))
            .collect::<Vec<_>>());
    }
    Some(Machine {
        id: id.into(),
        label: if label.is_empty() { id.into() } else { label },
        description: clean(v["description"].as_str().unwrap_or_default(), 200),
        facts,
        host: host.into(),
        user: user.into(),
        port,
    })
}
pub fn list_agent_machines(registry: &Value) -> Vec<Machine> {
    let mut by_id = BTreeMap::new();
    for machine in registry["connections"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(row)
    {
        by_id
            .entry(machine.id.clone())
            .and_modify(|slot| *slot = None)
            .or_insert(Some(machine));
    }
    by_id.into_values().flatten().collect()
}
pub fn find_agent_machine<'a>(machines: &'a [Machine], id: &str) -> Option<&'a Machine> {
    let mut matches = machines.iter().filter(|m| m.id == id);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}
pub fn machine_target(m: &Machine) -> String {
    let mut base = if m.user.is_empty() {
        m.host.clone()
    } else {
        format!("{}@{}", m.user, m.host)
    };
    if m.port != 22 {
        base.push_str(&format!(":{}", m.port));
    }
    base
}
pub fn ssh_machine_overrides(m: &Machine) -> Value {
    json!({"env_type":"ssh","ssh_host":m.host,"ssh_user":m.user,"ssh_port":m.port,
        "ssh_sync_files":false,"ssh_passthrough_env":false,"ssh_allow_empty_user":true})
}
