//! Persist turn markers before publication. The session-store owner serializes route writes.
use super::session_contract::{AuthorityRefusal, SessionResult};
use crate::{
    cron::jobs_time::{parse_iso, utc_iso},
    persistence::{
        authority::bindings::SessionBindingRepository,
        conversation::sessions::{SessionRecord, SessionRepository},
        core::identity::SessionId,
        gateway::routing::RoutingRepository,
    },
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
pub const CHAT_ADOPTED_MARKER: &str = "_chat_adopted";
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}
pub fn chat_owned(config: &Value) -> bool {
    config.get("_reset_from").is_some() || truthy(&config[CHAT_ADOPTED_MARKER])
}
pub fn is_delegate_child_row(row: &SessionRecord) -> bool {
    let cfg = json!(row.model_config);
    (truthy(&cfg["_delegate_from"]) || row.created_source.as_deref() == Some("subagent"))
        && !chat_owned(&cfg)
}
pub fn is_session_ended_in_db(
    sessions: &impl SessionRepository,
    sid: &SessionId,
    pending: bool,
) -> bool {
    if pending || sid.0.is_empty() {
        return false;
    }
    match sessions.get(sid.clone()) {
        Ok(Some(row)) => row.end_reason.is_some() || is_delegate_child_row(&row),
        Ok(None) => true,
        Err(_) => false,
    }
}
pub fn local_receipt_target(
    bindings: &impl SessionBindingRepository,
    entry: &Value,
) -> Option<String> {
    if entry["origin"]["platform"] != "local" {
        return None;
    }
    let b = bindings
        .receipt(&SessionId(entry["origin"]["chat_id"].as_str()?.to_owned()))
        .ok()?;
    if entry["session_key"] != b.route {
        return None;
    }
    b.entry
        .get("session_id")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
}
pub fn api_bound(bindings: &impl SessionBindingRepository, entry: &Value) -> bool {
    if entry["origin"]["platform"] != "api_server" {
        return false;
    }
    let Some(sid) = entry["origin"]["chat_id"].as_str() else {
        return false;
    };
    bindings
        .api_binding(&SessionId(sid.into()))
        .ok()
        .flatten()
        .is_some_and(|b| b.entry.get("session_key") == Some(&entry["session_key"]))
}
fn setting(key: &str, default: f64) -> f64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}
pub fn crash_turn_max_age() -> i64 {
    ((setting("AMATERAS_AGENT_TIMEOUT", 1800.0).max(1.0) * 2.0) as i64).max(3600)
}
pub fn auto_continue_freshness_window() -> f64 {
    setting("AMATERAS_AUTO_CONTINUE_FRESHNESS", 3600.0)
}
fn epoch(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| parse_iso(v.as_str()?))
}
pub fn is_live_turn_marker(entry: &Value, now: f64, max_age: i64) -> bool {
    truthy(&entry["active_turn_token"])
        && entry["suspended"] != true
        && epoch(&entry["active_turn_started_at"])
            .is_some_and(|start| max_age <= 0 || now - start <= max_age as f64)
}
pub fn reset_resume(entry: &mut Value) {
    entry["resume_pending"] = json!(false);
    entry["resume_reason"] = Value::Null;
    entry["last_resume_marked_at"] = Value::Null;
}
pub fn discard_active_turn_marker(entry: &mut Value) -> bool {
    if !truthy(&entry["active_turn_token"]) && entry["active_turn_started_at"].is_null() {
        return false;
    }
    entry["active_turn_token"] = Value::Null;
    entry["active_turn_started_at"] = Value::Null;
    true
}
pub fn mark_resume_pending(entry: &mut Value, reason: &str, now: f64) -> bool {
    if !entry.is_object() || entry["suspended"] == true || !now.is_finite() {
        return false;
    }
    entry["resume_pending"] = json!(true);
    entry["resume_reason"] = json!(reason);
    entry["last_resume_marked_at"] = json!(utc_iso(now));
    true
}
pub fn clear_resume_pending(entry: &mut Value) -> bool {
    if entry["resume_pending"] != true {
        return false;
    }
    reset_resume(entry);
    true
}
pub fn suspend_session(entry: &mut Value) -> bool {
    if !entry.is_object() || entry["suspended"] == true {
        return false;
    }
    entry["suspended"] = json!(true);
    true
}
pub fn mark_turn_active(
    entry: &mut Value,
    token: &str,
    expected_session: Option<&str>,
    now: f64,
    cancelled: bool,
) -> bool {
    if !entry.is_object()
        || cancelled
        || token.is_empty()
        || !now.is_finite()
        || expected_session.is_some_and(|s| entry["session_id"] != s)
    {
        return false;
    }
    entry["active_turn_token"] = json!(token);
    entry["active_turn_started_at"] = json!(utc_iso(now));
    entry["updated_at"] = json!(utc_iso(now));
    true
}
pub fn clear_turn_active(entry: &mut Value, token: &str) -> bool {
    !token.is_empty() && entry["active_turn_token"] == token && discard_active_turn_marker(entry)
}
pub struct StopDurableTarget {
    pub session_key: String,
    pub session_id: String,
    pub expected_token: Option<String>,
    pub clear_resume: bool,
    pub expected_resume_marked_at: Value,
}
pub fn snapshot_stop_targets(
    entries: &BTreeMap<String, Value>,
    keys: &[String],
    marker_key: Option<&str>,
    token: Option<&str>,
) -> Vec<StopDurableTarget> {
    let mut seen = HashSet::new();
    let marker = marker_key
        .filter(|k| !k.is_empty())
        .or_else(|| keys.iter().find(|k| !k.is_empty()).map(String::as_str));
    keys.iter()
        .map(String::as_str)
        .chain(marker_key)
        .filter(|key| !key.is_empty() && seen.insert((*key).to_owned()))
        .filter_map(|key| {
            let entry = entries.get(key)?;
            let expected_token = token
                .filter(|v| !v.is_empty() && marker == Some(key))
                .map(String::from);
            let clear_resume = entry["resume_pending"] == true;
            if expected_token.is_none() && !clear_resume {
                return None;
            }
            Some(StopDurableTarget {
                session_key: key.into(),
                session_id: entry["session_id"].as_str()?.into(),
                expected_token,
                clear_resume,
                expected_resume_marked_at: entry["last_resume_marked_at"].clone(),
            })
        })
        .collect()
}
pub fn clear_stopped_turn_state(entry: &mut Value, target: &StopDurableTarget) -> (bool, bool) {
    if entry["session_key"] != target.session_key || entry["session_id"] != target.session_id {
        return (false, false);
    }
    let clear = target
        .expected_token
        .as_deref()
        .is_some_and(|v| entry["active_turn_token"] == v);
    let resume = target.clear_resume
        && entry["resume_pending"] == true
        && (entry["active_turn_token"].is_null() || clear)
        && entry["last_resume_marked_at"] == target.expected_resume_marked_at;
    if clear {
        discard_active_turn_marker(entry);
    }
    if resume {
        reset_resume(entry)
    }
    (clear, resume)
}
pub type TurnStrikes = BTreeMap<String, (String, Option<String>)>;
pub fn turn_strikes(
    entries: &BTreeMap<String, Value>,
    now: f64,
    max_age: i64,
    keys: Option<&HashSet<String>>,
) -> TurnStrikes {
    entries
        .iter()
        .filter_map(|(key, e)| {
            let live = is_live_turn_marker(e, now, max_age);
            if keys.map_or(!live, |set| !set.contains(key)) {
                return None;
            }
            let conversation = e["created_at"]
                .as_str()
                .or_else(|| e["session_id"].as_str())?
                .into();
            let token = if live {
                e["active_turn_token"].as_str().map(String::from)
            } else {
                None
            };
            Some((key.clone(), (conversation, token)))
        })
        .collect()
}
pub fn update_entry(
    repo: &impl RoutingRepository,
    scope: &str,
    entries: &mut BTreeMap<String, Value>,
    key: &str,
    mutate: impl FnOnce(&mut Value) -> bool,
) -> SessionResult<bool> {
    let Some(mut candidate) = entries.get(key).cloned() else {
        return Ok(false);
    };
    if !candidate.is_object() || candidate["session_key"] != key || !mutate(&mut candidate) {
        return Ok(false);
    }
    if candidate["session_key"] != key {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    repo.upsert_routing_entry(key, &candidate.to_string(), scope)
        .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
    entries.insert(key.into(), candidate);
    Ok(true)
}
pub fn recover_interrupted_turns(
    repo: &impl RoutingRepository,
    scope: &str,
    entries: &mut BTreeMap<String, Value>,
    now: f64,
    max_age: i64,
) -> SessionResult<usize> {
    let mut promoted = 0;
    for key in entries.keys().cloned().collect::<Vec<_>>() {
        update_entry(repo, scope, entries, &key, |e| {
            if !truthy(&e["active_turn_token"]) {
                return false;
            }
            if is_live_turn_marker(e, now, max_age) {
                if e["resume_pending"] == true {
                    if e["last_resume_marked_at"].is_null() {
                        e["last_resume_marked_at"] = json!(utc_iso(now))
                    }
                } else if mark_resume_pending(e, "restart_interrupted", now) {
                    promoted += 1
                }
            }
            discard_active_turn_marker(e)
        })?;
    }
    Ok(promoted)
}
pub fn prune_candidates(
    entries: &BTreeMap<String, Value>,
    days: i64,
    now: f64,
    confirmed_idle: impl Fn(&str) -> bool,
) -> Vec<String> {
    if days <= 0 {
        return vec![];
    }
    let cutoff = now - days as f64 * 86400.0;
    entries
        .iter()
        .filter(|(k, v)| {
            v["suspended"] != true
                && epoch(&v["updated_at"]).is_some_and(|t| t < cutoff)
                && confirmed_idle(k)
        })
        .map(|(k, _)| k.clone())
        .collect()
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_AGENT_TIMEOUT", InputType::Number, Some("1800")),
        Input::new("AMATERAS_AUTO_CONTINUE_FRESHNESS", InputType::Text, None),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    StopDurableTarget {
        session_key,
        session_id,
        expected_token,
        clear_resume,
        expected_resume_marked_at,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        created_source,
        model_config,
    }
}

pub const AUTO_CONTINUE_FRESHNESS_SECS_DEFAULT: usize = 60 * 60;

crate::native::inputs::selectors! {
    @module membership;
    Config {
        reset_from ["_reset_from"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        delegate_from ["_delegate_from"],
    }
}

crate::native::inputs::assign! {
    Candidate {
        set_active_turn_started_at ["active_turn_started_at"],
        set_updated_at ["updated_at"],
    }
}

crate::native::inputs::checks! {
    Row {
        created_source_is_subagent ["created_source"] eq => "subagent",
    }
}
