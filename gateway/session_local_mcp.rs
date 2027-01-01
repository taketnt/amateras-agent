//! Split transient ACP transports from durable editor receipts.
use super::session_contract::{AuthorityRefusal, SessionResult};
use crate::tools::mcp::schema::sanitize_mcp_name_component;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

fn canonical(value: &Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars() {
        if (' '..='~').contains(&c) {
            out.push(c)
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04x}"))
            }
        }
    }
    out
}
fn hash(data: &str) -> String {
    format!("{:x}", Sha256::digest(data.as_bytes()))
}
pub fn fingerprint(servers: &Value) -> String {
    hash(&canonical(servers))
}
pub fn session_scope(profile: &str, id: &str) -> String {
    format!("editor-session:{}", hash(&format!("{profile}:{id}")))
}
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::with_context(
        "invalid_params",
        Some("editor.mcp_servers"),
        Some("unusable server spec"),
    )
}
fn pairs(value: &Value) -> bool {
    value.as_array().is_some_and(|a| {
        a.iter()
            .all(|e| e["name"].is_string() && e["value"].is_string())
    })
}
pub fn validate_servers(servers: &Value) -> SessionResult<()> {
    let list = servers.as_array().ok_or_else(invalid)?;
    if list.len() > 16 || canonical(servers).len() > 65536 {
        return Err(invalid());
    }
    let mut names = HashSet::new();
    for s in list {
        let name = s["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .ok_or_else(invalid)?;
        if !names.insert(name) {
            return Err(invalid());
        }
        let valid = match s.get("type").map_or(Some("stdio"), Value::as_str) {
            Some("stdio") => {
                s["command"].is_string()
                    && s["args"]
                        .as_array()
                        .is_some_and(|a| a.iter().all(Value::is_string))
                    && pairs(&s["env"])
            }
            Some("http" | "sse") => s["url"].is_string() && pairs(&s["headers"]),
            _ => false,
        };
        if !valid {
            return Err(invalid());
        }
    }
    Ok(())
}
pub struct PrivateServers(Value);
impl PrivateServers {
    pub fn transports(&self) -> &Value {
        &self.0
    }
    pub fn server_names(&self, scope: &str) -> Vec<String> {
        self.0
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, s)| {
                let tag = hash(&format!("{scope}:{i}"));
                format!(
                    "editor_{}_{}",
                    sanitize_mcp_name_component(s["name"].as_str().unwrap_or_default()),
                    &tag[..8]
                )
            })
            .collect()
    }
}
fn separate(servers: &mut Value) -> SessionResult<PrivateServers> {
    validate_servers(servers)?;
    let digest = fingerprint(servers);
    Ok(PrivateServers(std::mem::replace(
        servers,
        json!({"fingerprint":digest}),
    )))
}
pub fn private_editor_request(request: &mut Value) -> SessionResult<Option<PrivateServers>> {
    let Some(list) = request
        .get_mut("editor")
        .and_then(|e| e.get_mut("mcp_servers"))
    else {
        return Ok(None);
    };
    if list.as_array().is_some_and(Vec::is_empty) {
        return Ok(None);
    }
    separate(list).map(Some)
}
pub fn private_mutation_payload(
    operation: &str,
    mut payload: Value,
) -> SessionResult<(Value, Option<PrivateServers>)> {
    if operation == "editor_mcp" {
        if payload.as_object().map(|o| o.len()) != Some(1) || payload.get("mcp_servers").is_none() {
            return Err(invalid());
        }
    } else if operation != "branch" || payload.get("mcp_servers").is_none() {
        return Ok((payload, None));
    }
    let servers = separate(&mut payload["mcp_servers"])?;
    Ok((payload, Some(servers)))
}

crate::native::inputs::fields! {
    Request {
        editor || {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        tools_changed,
    }
}

pub const RELIST_TIMEOUT: usize = 5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Spec {
        env => [],
        type_field ["type"] => "stdio",
    }
}

crate::native::inputs::required! {
    Data {
        fingerprint,
        names,
        schemas,
        scope,
    }
    Err {
        loc,
        type_field ["type"],
    }
    Payload {
        mcp_servers,
    }
    Prepared {
        snapshot,
    }
    Receipt {
        policy,
        session_id,
    }
    Result {
        mcp_servers,
    }
    Spec {
        args,
        command,
        name,
        type_field ["type"],
        url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        names ["names"],
    }
    Gated {
        snapshot ["snapshot"],
    }
    Payload {
        mcp_servers ["mcp_servers"],
    }
}

crate::native::inputs::assign! {
    Config {
        set_transport ["transport"] => "sse",
    }
    Request {
        set_editor ["editor"],
    }
}
