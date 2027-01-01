//! Session automation codecs for carrying state across a compaction boundary.
//! Commands and scheduling are data here and never execute.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub const DEFAULT_MAX_TURNS: i64 = 250;
pub const DEFAULT_GATE_TIMEOUT_SECONDS: i64 = 300;
pub const DEFAULT_GATE_MAX_RETRIES: i64 = 3;
pub const DEFAULT_MAX_TICKS: i64 = 100;
pub const FOLDED_COMPLETION_TEXT: &str = "[folded into a later completion batch]";

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
    }
}
fn string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        _ => v.to_string(),
    }
}
fn field(v: &Value, default: &str) -> String {
    if truthy(v) {
        string(v)
    } else {
        default.into()
    }
}
fn int(v: &Value, default: i64) -> Result<i64, &'static str> {
    if !truthy(v) {
        return Ok(default);
    }
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::String(s) => s.trim().parse().map_err(|_| "invalid automation integer"),
        _ => v
            .as_i64()
            .or_else(|| {
                v.as_f64()
                    .filter(|n| *n >= i64::MIN as f64 && *n < -(i64::MIN as f64))
                    .map(|n| n as i64)
            })
            .ok_or("invalid automation integer"),
    }
}
fn float(v: &Value) -> Result<f64, &'static str> {
    if !truthy(v) {
        return Ok(0.0);
    }
    match v {
        Value::Bool(_) => Some(1.0),
        Value::String(s) => s.trim().parse().ok(),
        _ => v.as_f64(),
    }
    .filter(|n| n.is_finite())
    .ok_or("invalid automation number")
}

pub fn goal_contract(data: &Value) -> Value {
    let mut out = json!({});
    for key in [
        "outcome",
        "verification",
        "constraints",
        "boundaries",
        "stop_when",
    ] {
        out[key] = field(&data[key], "").trim().into();
    }
    out
}
pub fn goal_gate(data: &Value) -> Result<Value, &'static str> {
    let mut frozen = json!({});
    if let Some(m) = data["frozen"].as_object() {
        for (k, v) in m {
            frozen[k] = string(v).into();
        }
    }
    let exit = &data["last_exit_code"];
    Ok(
        json!({"command":field(&data["command"],""),"timeout_seconds":int(&data["timeout_seconds"],DEFAULT_GATE_TIMEOUT_SECONDS)?,
        "max_retries":int(&data["max_retries"],DEFAULT_GATE_MAX_RETRIES)?,"attempts":int(&data["attempts"],0)?,
        "last_exit_code":if exit.is_null(){Value::Null}else{int(exit,0)?.into()},"frozen":frozen,
        "last_output_tail":field(&data["last_output_tail"],"")}),
    )
}

fn parse(raw: &str) -> Result<Value, &'static str> {
    let data: Value = serde_json::from_str(raw).map_err(|_| "invalid automation JSON")?;
    if !data.is_object() {
        return Err("expected automation object");
    }
    Ok(data)
}

macro_rules! codec {
    ($name:ident,$decode:ident) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(Value);
        impl $name {
            pub fn from_json(raw: &str) -> Result<Self, &'static str> {
                Ok(Self($decode(&parse(raw)?)?))
            }
            pub fn to_json(&self) -> String {
                self.0.to_string()
            }
            pub fn as_value(&self) -> &Value {
                &self.0
            }
        }
    };
}
codec!(GoalState, goal);
codec!(HeartbeatState, heartbeat);
codec!(LoopState, loop_state);

fn goal(d: &Value) -> Result<Value, &'static str> {
    let subs: Vec<_> = d["subgoals"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| string(v).trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    let gates = d["gates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| !field(&g["command"], "").trim().is_empty())
        .map(goal_gate)
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = json!({
        "goal":d.get("goal").cloned().unwrap_or_else(||"".into()),
        "status":d.get("status").cloned().unwrap_or_else(||"active".into()),
        "edited_round_key":field(&d["edited_round_key"],""),
        "max_turns":int(&d["max_turns"],DEFAULT_MAX_TURNS)?,
        "subgoals":subs,"contract":goal_contract(&d["contract"]),"gates":gates,
        "waiting_on_pid":if truthy(&d["waiting_on_pid"]){int(&d["waiting_on_pid"],0)?.into()}else{Value::Null},
        "waiting_on_session":truthy(&d["waiting_on_session"]).then(||string(&d["waiting_on_session"])),
    });
    for key in [
        "round",
        "turns_used",
        "consecutive_parse_failures",
        "consecutive_transport_failures",
        "waiting_on_delegations",
    ] {
        out[key] = int(&d[key], 0)?.into()
    }
    for key in [
        "created_at",
        "resumed_at",
        "last_turn_at",
        "waiting_until",
        "waiting_since",
    ] {
        out[key] = float(&d[key])?.into()
    }
    for key in [
        "last_verdict",
        "last_reason",
        "paused_reason",
        "waiting_reason",
    ] {
        out[key] = d[key].clone()
    }
    Ok(out)
}
fn heartbeat(d: &Value) -> Result<Value, &'static str> {
    Ok(
        json!({"prompt":field(&d["prompt"],""),"status":field(&d["status"],"active"),
    "interval_seconds":int(&d["interval_seconds"],0)?,"created_at":float(&d["created_at"])?,
    "last_fired_at":float(&d["last_fired_at"])?,"fire_count":int(&d["fire_count"],0)?}),
    )
}
fn loop_state(d: &Value) -> Result<Value, &'static str> {
    let mut out = json!({
        "route":d["route"].as_object().cloned().unwrap_or_default(),
        "paused_reason":d["paused_reason"],"last_stop_reason":d["last_stop_reason"],
        "max_ticks":match d.get("max_ticks"){None=>DEFAULT_MAX_TICKS,Some(v)=>int(v,0)?}
    });
    for (k, default) in [("prompt", ""), ("mode", "interval"), ("status", "active")] {
        out[k] = d.get(k).cloned().unwrap_or_else(|| default.into());
    }
    for k in ["times", "ticks_fired"] {
        out[k] = int(&d[k], 0)?.into()
    }
    for k in [
        "interval_seconds",
        "current_delay",
        "created_at",
        "last_fired_at",
        "next_due_at",
    ] {
        out[k] = float(&d[k])?.into()
    }
    for k in ["until", "last_response_digest", "queued_turn"] {
        out[k] = field(&d[k], "").into()
    }
    for k in ["quiet", "awaiting_response"] {
        out[k] = truthy(&d[k]).into()
    }
    Ok(out)
}

// Match Python's ensure_ascii on identity values, including supplementary characters.
fn ascii_json(value: &Value) -> String {
    let mut out = String::new();
    for c in value.to_string().encode_utf16() {
        if c < 127 {
            out.push(c as u8 as char)
        } else {
            write!(&mut out, "\\u{c:04x}").unwrap();
        }
    }
    out
}
pub fn goal_round_key(state: &GoalState) -> String {
    let d = state.as_value();
    if let Some(key) = d["edited_round_key"].as_str().filter(|s| !s.is_empty()) {
        return key.into();
    }
    let time = d["created_at"].as_f64().unwrap_or_default();
    let mut stamp = format!("{time:?}");
    if let Some((mantissa, e)) = stamp.split_once('e') {
        if let Ok(exp) = e.parse::<i32>() {
            stamp = format!("{mantissa}e{exp:+03}")
        }
    }
    let encoded = format!("[{stamp}, {}, {}]", ascii_json(&d["goal"]), d["round"]);
    format!("{:x}", Sha256::digest(encoded.as_bytes()))[..16].to_owned()
}
pub fn automation_descriptor(payload: &Value) -> Option<&Value> {
    [
        &payload["local_automation_v1"],
        &payload["native_text_v1"]["automation"],
    ]
    .into_iter()
    .find(|v| truthy(v))
    .filter(|v| v.is_object())
}
pub fn process_completion_identity(process_id: &str, started_at: &Value) -> Option<Value> {
    (!process_id.is_empty() && !started_at.is_null())
        .then(|| json!(["completion", process_id, started_at]))
}
pub fn encode_completion_identity(identity: &Value) -> String {
    ascii_json(identity)
}
pub fn admits_identity(payload: &Value, identity: &str) -> bool {
    let Some(d) = automation_descriptor(payload) else {
        return false;
    };
    match d.get("identities") {
        Some(list) => list
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == identity)),
        None => d["identity"] == identity,
    }
}
pub fn folded_payload(mut payload: Value) -> Value {
    if !payload.is_object() {
        return payload;
    }
    payload["text"] = FOLDED_COMPLETION_TEXT.into();
    let descriptor = if truthy(&payload["local_automation_v1"]) {
        payload.get_mut("local_automation_v1")
    } else {
        payload.pointer_mut("/native_text_v1/automation")
    };
    if let Some(d) = descriptor.and_then(Value::as_object_mut) {
        d.remove("identities");
    }
    payload
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct GoalContract {
        outcome: String => "",
        verification: String => "",
        constraints: String => "",
        boundaries: String => "",
        stop_when: String => "",
    }
}

crate::native::inputs::fields! {
    Payload {
        local_automation_v1,
        native_text_v1,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        attempts || 0,
        command || "",
        contract,
        frozen,
        gates || [],
        goal => "",
        last_exit_code,
        last_output_tail || "",
        last_reason,
        last_stop_reason,
        last_verdict,
        max_retries,
        max_turns,
        mode => "interval",
        paused_reason,
        prompt => "",
        resumed_at || 0,
        round || 0,
        route,
        status => "active",
        subgoals || [],
        timeout_seconds,
        waiting_on_pid,
        waiting_on_session,
        waiting_reason,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        identity,
    }
}

crate::native::inputs::required! {
    Data {
        last_exit_code,
        waiting_on_pid,
        waiting_on_session,
    }
    Descriptor {
        identities,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Descriptor {
        identities ["identities"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        edited_round_key || "",
    }
    Native {
        automation,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_text ["text"],
    }
}
