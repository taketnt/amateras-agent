//! Session-owned operation cards. No connection or credential transport.
use super::session_contract::{AuthorityRefusal, SessionActor, SessionRef, SessionResult};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const METHODS: [&str; 4] = [
    "connection.respond",
    "connectors.operation.status",
    "connectors.operation.wake",
    "connectors.connect",
];
pub fn session_owned(p: &Value) -> bool {
    p["owner"]["type"] == "session"
}
pub fn wire_code(reason: &str) -> u16 {
    match reason {
        "invalid_params" => 4000,
        "unknown_target" | "unknown_operation" => 4004,
        "connectors_unavailable" => 4031,
        "connector_request_failed" => 5034,
        _ => 4002,
    }
}
pub trait Operations {
    /// Verify the live session and route. Only return public UI fields.
    fn snapshot(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
        id: Option<&str>,
    ) -> SessionResult<Option<Value>>;
    fn manage_connections(&self, target: &SessionRef) -> bool;
}
fn fail(s: &str) -> AuthorityRefusal {
    AuthorityRefusal::new(s)
}
fn view(mut v: Value) -> SessionResult<Value> {
    if !v.is_object() || !v["targets"].is_array() {
        return Err(fail("unknown_operation"));
    }
    v["settled"] = json!(!v["settled_at"].is_null());
    Ok(v)
}
pub fn pending_connection(
    host: &impl Operations,
    actor: &SessionActor,
    target: &SessionRef,
) -> SessionResult<Option<Value>> {
    actor.require(target, "session:read")?;
    host.snapshot(actor, target, None)?.map(view).transpose()
}
fn required(v: &Value) -> SessionResult<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| fail("invalid_params"))
}
fn target<'a>(v: &'a Value, name: &str) -> SessionResult<&'a Value> {
    let row = v["targets"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["name"] == name))
        .ok_or_else(|| fail("unknown_target"))?;
    if !matches!(row["kind"].as_str(), Some("plugin" | "skill" | "mcp")) {
        return Err(fail("connectors_unavailable"));
    }
    Ok(row)
}
fn answer(v: &Value, a: &Value) -> SessionResult<Value> {
    let bad = || fail("invalid_answer");
    if !a.is_object()
        || (!a["said"].is_null() && !a["said"].is_string())
        || (!a["settled_by"].is_null()
            && !matches!(
                a["settled_by"].as_str(),
                Some("continue" | "deadline" | "interrupt" | "all_resolved")
            ))
    {
        return Err(bad());
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(list) = a.get("targets") {
        for r in list.as_array().ok_or_else(bad)? {
            let name = required(&r["name"]).map_err(|_| bad())?;
            if !seen.insert(name)
                || !r["env"].is_null()
                || !matches!(r["status"].as_str(), Some("approved" | "skipped"))
                || (!r["detail"].is_null() && !r["detail"].is_string())
            {
                return Err(bad());
            }
            target(v, name)?;
            let mut row = json!({"name":name,"status":r["status"]});
            if r["detail"].is_string() {
                row["detail"] = r["detail"].clone();
            }
            rows.push(row);
        }
    }
    let mut out = json!({"targets":rows});
    for k in ["said", "settled_by"] {
        if a[k].is_string() {
            out[k] = a[k].clone();
        }
    }
    Ok(out)
}
pub enum Action {
    Wake,
    Respond(Value),
    Reissue(Vec<String>),
}
/// Hosts must recheck owner, op_id, sequence and policy atomically before applying.
pub enum Resolution {
    Status(Value),
    Pending {
        owner: SessionRef,
        op_id: String,
        sequence: u64,
        action: Action,
    },
}
pub fn handle(
    host: &impl Operations,
    actor: &SessionActor,
    method: &str,
    p: &Value,
) -> SessionResult<Resolution> {
    if !METHODS.contains(&method) || !session_owned(p) {
        return Err(fail("invalid_params"));
    }
    let owner = SessionRef {
        profile_id: actor.profile_id.clone(),
        session_id: required(&p["owner"]["session_id"])?.into(),
    };
    if !p["profile"].is_null() && p["profile"].as_str() != Some(owner.profile_id.as_str()) {
        return Err(fail("profile_mismatch"));
    }
    actor.require(
        &owner,
        if method == METHODS[1] {
            "session:read"
        } else {
            "session:control"
        },
    )?;
    let id = if method == METHODS[3] {
        None
    } else {
        Some(required(&p["op_id"])?)
    };
    let v = view(
        host.snapshot(actor, &owner, id)?
            .ok_or_else(|| fail("unknown_operation"))?,
    )?;
    let op_id = required(&v["op_id"])?.to_owned();
    if id.is_some_and(|s| s != op_id) {
        return Err(fail("unknown_operation"));
    }
    if method == METHODS[1] {
        return Ok(Resolution::Status(v));
    }
    let sequence = v["seq"].as_u64().ok_or_else(|| fail("unknown_operation"))?;
    let action = match method {
        "connectors.operation.wake" => Action::Wake,
        "connection.respond" => Action::Respond(answer(&v, &p["result"])?),
        _ => {
            if p["reconnect"] != true {
                return Err(fail("invalid_params"));
            }
            if v["settled"] == true {
                return Err(fail("reissue_refused"));
            }
            if !host.manage_connections(&owner) {
                return Err(fail("connectors_unavailable"));
            }
            let list = p["connectors"]
                .as_array()
                .filter(|a| !a.is_empty())
                .ok_or_else(|| fail("invalid_params"))?;
            let mut names = Vec::new();
            let mut kind = None;
            for k in ["alias", "connection_id"] {
                if !p[k].is_null() && (list.len() != 1 || required(&p[k]).is_err()) {
                    return Err(fail("invalid_params"));
                }
            }
            for item in list {
                let name = required(item)?;
                let t = target(&v, name)?;
                if (!p["alias"].is_null() && p["alias"] != t["alias"])
                    || (!p["connection_id"].is_null()
                        && p["connection_id"] != t["repair_id"]
                        && p["connection_id"] != t["connection_id"])
                {
                    return Err(fail("unknown_target"));
                }
                if kind.replace(&t["kind"]).is_some_and(|k| k != &t["kind"])
                    || names.iter().any(|s: &String| s == name)
                {
                    return Err(fail("invalid_params"));
                }
                names.push(name.to_owned());
            }
            Action::Reissue(names)
        }
    };
    Ok(Resolution::Pending {
        owner,
        op_id,
        sequence,
        action,
    })
}

crate::hermes_cli::config::readers! {
    Config {
        agent_disabled_toolsets ["agent", "disabled_toolsets"],
    }
}

crate::native::inputs::fields! {
    Params {
        owner,
        result,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Snapshot {
        settled_at,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Owner {
        type_field ["type"],
    }
}

crate::native::inputs::checks! {
    Owner {
        type_is_session ["type"] eq => "session",
    }
    Snapshot {
        settled_at_is_not_null ["settled_at"] ne => null,
    }
}
