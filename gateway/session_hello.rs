//! Session handshake. The host binds a transport to authenticated profiles.
use super::session_contract::{AuthorityRefusal, SessionResult};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const MAX_HELLO_SESSIONS: usize = 256;
pub trait HelloHost {
    fn interactive(&self, method: &str) -> bool;
    /// Verify local desktop claims independently. Never boot from a client flag.
    fn apply_capabilities(&mut self, params: &Value) -> SessionResult<Value>;
    fn report_activity(&mut self, params: &Value) -> SessionResult<()>;
    fn skin_etag(&self) -> &str {
        ""
    }
    /// Resolve the authorized owner, adopt before restoration, and include outstanding requests.
    fn events_since(
        &mut self,
        profile: Option<&str>,
        session: &str,
        last_seen: u64,
        epoch: Option<&str>,
        max_bytes: Option<usize>,
    ) -> SessionResult<Value>;
}
fn invalid(field: &str) -> AuthorityRefusal {
    AuthorityRefusal::with_context("invalid_params", Some(field), None)
}
pub fn capabilities(host: &mut impl HelloHost, p: &Value) -> SessionResult<Value> {
    if !host.interactive("client.capabilities") {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    validate_caps(p)?;
    host.apply_capabilities(p)
}
fn validate_caps(p: &Value) -> SessionResult<()> {
    if !p.is_object() {
        return Err(invalid("capabilities"));
    }
    if !p["client"].is_null() && super::session_client::client_problem(&p["client"]).is_some() {
        return Err(invalid("capabilities.client"));
    }
    Ok(())
}
pub fn activity(host: &mut impl HelloHost, p: &Value) -> SessionResult<Value> {
    if !host.interactive("client.activity") {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    if !p.is_object() {
        return Err(invalid("activity"));
    }
    if let Some(problem) = super::session_presence::activity_problem(p) {
        return Err(AuthorityRefusal::with_context(
            "invalid_params",
            Some("activity"),
            Some(problem),
        ));
    }
    host.report_activity(p)?;
    Ok(json!({}))
}
pub fn hello(host: &mut impl HelloHost, p: &Value) -> SessionResult<Value> {
    if !p.is_object() {
        return Err(invalid("params"));
    }
    let mut caps = p["capabilities"].clone();
    if caps.is_null() {
        caps = json!({});
    }
    validate_caps(&caps)?;
    for key in ["watermarks", "session_epochs", "session_profiles"] {
        if !p[key].is_null()
            && p[key]
                .as_object()
                .is_none_or(|m| m.len() > MAX_HELLO_SESSIONS)
        {
            return Err(invalid(key));
        }
    }
    let mut budget = if p["replay_budget_bytes"].is_null() {
        None
    } else {
        Some(
            p["replay_budget_bytes"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| invalid("replay_budget_bytes"))?,
        )
    };
    let applied = host.apply_capabilities(&caps)?;
    let mut replay = Vec::new();
    let mut requests = Vec::new();
    let mut seen = BTreeSet::new();
    for (sid, mark) in p["watermarks"].as_object().into_iter().flatten() {
        let profile = &p["session_profiles"][sid.as_str()];
        let epoch = p["session_epochs"][sid.as_str()]
            .as_str()
            .filter(|s| !s.is_empty());
        let result = match mark.as_u64() {
            Some(n) if profile.is_null() || profile.is_string() => host.events_since(
                profile.as_str().filter(|s| !s.is_empty()),
                sid,
                n,
                epoch,
                budget,
            ),
            _ => Err(invalid("watermarks")),
        };
        let mut w = match result {
            Ok(mut v) if v.is_object() => {
                for request in v["open_requests"].as_array().into_iter().flatten() {
                    let id = &request["id"];
                    if seen.insert(
                        id.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| id.to_string()),
                    ) {
                        requests.push(request.clone());
                    }
                }
                if let Some(left) = budget.as_mut() {
                    if v["events"].as_array().is_some_and(|a| !a.is_empty()) {
                        *left = left.saturating_sub(v["events"].to_string().len());
                    }
                }
                v["error"] = Value::Null;
                v
            }
            other => {
                json!({"events":[],"latest_seq":0,"last_sequence":0,"epoch":"","replay_epoch":"","truncated":false,
                "snapshot_required":false,"count":0,"error":other.err().map(|e|e.reason).unwrap_or_else(||"invalid_params".into())})
            }
        };
        w["session_id"] = json!(sid);
        w["open_requests"] = Value::Null;
        replay.push(w);
    }
    Ok(
        json!({"capabilities_result":applied,"skin_etag":host.skin_etag(),"per_session_replay":replay,"open_requests":requests}),
    )
}

crate::native::inputs::fields! {
    Params {
        capabilities,
        replay_budget_bytes,
        session_epochs,
        session_profiles,
        watermarks,
    }
    Request {
        id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        open_requests || [],
    }
}

crate::native::inputs::required! {
    Entry {
        events,
    }
}

crate::native::inputs::assign! {
    Call {
        set_max_bytes ["max_bytes"],
        set_replay_epoch ["replay_epoch"],
    }
}
