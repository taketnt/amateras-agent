//! Observe goal rounds and validate explicit continuation plans. No judging, polling or dispatch.
use super::{
    platform_registry::core_ships_platform,
    response_filters::display_kind_for_event,
    run_heartbeat_acceptance::heartbeat_owner_is_current,
    run_loop_acceptance::{claim_of_identity, loop_tick_id, LOOP_TICK_METADATA},
    session_display::TurnDisplay,
};
use crate::session_rules::automation::{goal_round_key, GoalState, LoopState, DEFAULT_MAX_TURNS};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub const QUEUED_TICK_GRACE_SECONDS: f64 = 30.0;
pub fn goal_max_turns_from_config(config: &Value) -> i64 {
    let v = &config["goals"]["max_turns"];
    v.as_i64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_MAX_TURNS)
}
pub fn goal_reply(
    event: &Value,
    internal: bool,
    display: &TurnDisplay,
    blocker: Option<u64>,
    accepts_reply: bool,
) -> String {
    if !accepts_reply
        || internal
        || event["inherit_channel_pin"] == true
        || display_kind_for_event(display, event).is_some()
        || !event["metadata"]["turn_author"].is_null()
    {
        return String::new();
    }
    let v = &event["_goal_reply"];
    if let Some(rows) = v.as_array() {
        return rows
            .iter()
            .filter_map(|row| {
                if row[0].as_u64()? > blocker? {
                    row[1].as_str()
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    v.as_str()
        .or_else(|| event["text"].as_str())
        .unwrap_or_default()
        .into()
}
pub fn final_text_for_post_turn_hooks(result: &Value, event: &Value) -> String {
    let text = result["final_response"]
        .as_str()
        .or_else(|| result.as_str())
        .unwrap_or("");
    if !text.trim().is_empty() {
        return text.into();
    }
    event["_streamed_final_response"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(text)
        .into()
}
pub fn synthetic_prompt_event(source: &Value, text: &str, internal: bool) -> Value {
    let mut origin = source.clone();
    if let Some(v) = origin.as_object_mut() {
        v.remove("message_id");
    }
    json!({"source":origin,"text":text,"message_type":"text","internal":internal,"inherit_channel_pin":true,"metadata":{}})
}
pub fn goal_wake_round(id: &str) -> (bool, Option<String>) {
    let Ok([producer, _, nonce]) = serde_json::from_str::<[Value; 3]>(id) else {
        return (false, None);
    };
    let Some(raw) = nonce.as_str().filter(|_| producer == "goal-continuation") else {
        return (false, None);
    };
    (true, raw.split_once(':').map(|(r, _)| r.to_owned()))
}
pub fn goal_continuation_is_current(
    event: &Value,
    state: Option<&GoalState>,
    waiting: bool,
    active_delegations: usize,
) -> bool {
    let round = if let Some(key) = event["_goal_round"].as_str().filter(|v| !v.is_empty()) {
        Some(key.to_owned())
    } else {
        if event["internal"] != true {
            return true;
        }
        let (goal, key) = goal_wake_round(event["message_id"].as_str().unwrap_or_default());
        if !goal {
            return true;
        }
        key
    };
    let Some(state) = state else { return false };
    let data = state.as_value();
    if data["status"] != "active" || waiting || active_delegations > 0 {
        return false;
    }
    match round {
        Some(key) => key == goal_round_key(state),
        None => event["text"]
            .as_str()
            .and_then(|s| s.split_once('\n'))
            .is_some_and(|(_, rest)| {
                data["goal"]
                    .as_str()
                    .is_some_and(|goal| rest.starts_with(&format!("Goal: {goal}\n\n")))
            }),
    }
}
pub struct PostTurn {
    pub goal_evidence: Option<String>,
    pub loop_response: Option<String>,
    pub tick: Option<String>,
}
pub fn run_post_turn_hooks(
    event: &Value,
    result: &Value,
    internal: bool,
    viewer_driven: bool,
    goal: Option<&GoalState>,
    loop_state: Option<&LoopState>,
) -> Option<PostTurn> {
    if viewer_driven {
        return None;
    }
    let ended = event["_setup_ended"] == true;
    let tick = loop_tick_id(event);
    if ended
        && event["_ended_setup_entry"].is_null()
        && !(internal && tick.is_some() && event["_loop_session_id"].is_string())
    {
        return None;
    }
    let failed = ended || result["failed"] == true || result["interrupted"] == true;
    let text = if failed {
        String::new()
    } else {
        final_text_for_post_turn_hooks(result, event)
    };
    let evidence = goal
        .filter(|s| {
            let data = s.as_value();
            let received = event["_received_at"].as_f64();
            !text.trim().is_empty()
                && data["status"] == "active"
                && received.is_none_or(|r| r >= data["created_at"].as_f64().unwrap_or(0.0))
        })
        .map(|_| text.clone());
    let unnamed = internal
        && event["message_id"].is_null()
        && event["metadata"].get(LOOP_TICK_METADATA).is_none();
    let response = loop_state
        .filter(|s| {
            let data = s.as_value();
            let queued = data["queued_turn"].as_str().unwrap_or_default();
            data["awaiting_response"] == true
                && (queued.is_empty() || tick.as_deref() == Some(queued) || unnamed)
        })
        .map(|_| text);
    Some(PostTurn {
        goal_evidence: evidence,
        loop_response: response,
        tick,
    })
}
pub struct Continuation<'a> {
    pub route: &'a str,
    pub source: &'a Value,
    pub stop_epoch: u64,
    pub current_epoch: u64,
    pub round: &'a str,
    pub authorized: bool,
    pub paused: bool,
    pub waiting: bool,
    pub active_delegations: usize,
    pub executing_admission: bool,
}
/// Coalesce inside the host's ordered admission write. A prepared event is not an admission.
pub fn queue_goal_continuation(
    input: &Continuation<'_>,
    state: &GoalState,
    decision: &Value,
    pending: &[Value],
    nonce: &str,
) -> Option<Value> {
    let platform = input.source["platform"].as_str()?;
    if !input.authorized
        || input.paused
        || input.waiting
        || input.active_delegations > 0
        || input.stop_epoch != input.current_epoch
        || input.route.is_empty()
        || (platform != "local" && !core_ships_platform(platform))
        || nonce.is_empty()
        || nonce.contains(':')
    {
        return None;
    }
    let round = goal_round_key(state);
    let data = state.as_value();
    if input.round != round || data["status"] != "active" || decision["should_continue"] != true {
        return None;
    }
    if let Some(max) = data["max_turns"].as_i64().filter(|n| *n > 0) {
        if data["turns_used"].as_i64().unwrap_or(0) >= max {
            return None;
        }
    }
    let prompt = decision["continuation_prompt"]
        .as_str()
        .filter(|s| !s.trim().is_empty())?;
    let principal = format!("automation:{}", input.route);
    for row in pending {
        let (goal, old) = goal_wake_round(row["request_id"].as_str().unwrap_or(""));
        if goal
            && row["principal_id"] == principal
            && (old.as_deref() == Some(round.as_str())
                || old.is_none() && row["payload"]["text"] == prompt)
        {
            return None;
        }
        if row["_goal_round"] == round {
            return None;
        }
    }
    let durable = platform == "local" || (input.executing_admission && platform != "api_server");
    let mut event = synthetic_prompt_event(input.source, prompt, durable);
    event["_goal_round"] = json!(round);
    if durable {
        let id = json!(["goal-continuation", input.route, format!("{round}:{nonce}")]).to_string();
        event["message_id"] = json!(id);
    }
    Some(event)
}
#[derive(Default)]
pub struct HeartbeatWatches(BTreeMap<String, (Value, String)>);
impl HeartbeatWatches {
    pub fn register(&mut self, key: &str, source: &Value, sid: &str) {
        if !key.is_empty() && !sid.is_empty() {
            self.0.insert(key.into(), (source.clone(), sid.into()));
        }
    }
    pub fn unregister(&mut self, key: &str) {
        self.0.remove(key);
    }
    pub fn poll_watch(
        &mut self,
        key: &str,
        current: Option<(&str, bool)>,
        gate: &WakeGate,
    ) -> Option<(&Value, &str)> {
        let Some((sid, _)) = current.filter(|(s, _)| !s.is_empty()) else {
            self.unregister(key);
            return None;
        };
        if !heartbeat_owner_is_current(sid, current) || !gate.eligible() || gate.busy {
            return None;
        }
        let (source, stored) = self.0.get_mut(key)?;
        *stored = sid.to_owned();
        Some((source, stored.as_str()))
    }
}
#[derive(Default)]
pub struct WakeGate {
    pub authorized: bool,
    pub adapter_ready: bool,
    pub due: bool,
    pub paused: bool,
    pub viewer_driven: bool,
    pub busy: bool,
    pub authority: bool,
    pub blocked_by_goal: bool,
}
impl WakeGate {
    fn eligible(&self) -> bool {
        self.authorized && self.adapter_ready && self.due && !self.paused && !self.viewer_driven
    }
}
pub fn loop_queues_behind_busy(state: &LoopState, authority: bool) -> bool {
    let d = state.as_value();
    authority
        && d["mode"] == "interval"
        && !d["prompt"]
            .as_str()
            .unwrap_or("")
            .trim_start()
            .starts_with('/')
}
pub fn loop_tick_event(
    source: &Value,
    wakeup: &str,
    claim: Option<&str>,
    sid: &str,
    quiet: bool,
) -> Value {
    let mut event = synthetic_prompt_event(source, wakeup, true);
    if let Some(key) = claim {
        event["metadata"][LOOP_TICK_METADATA] = json!(key);
        if !key.is_empty() {
            event["_loop_session_id"] = json!(sid)
        }
    }
    if quiet {
        event["_heartbeat_session_id"] = json!(sid)
    }
    event
}
pub fn loop_wakeup_due(state: &LoopState, now: f64, gate: &WakeGate) -> bool {
    let d = state.as_value();
    gate.eligible()
        && !gate.blocked_by_goal
        && d["status"] == "active"
        && d["awaiting_response"] == false
        && d["next_due_at"].as_f64().is_some_and(|t| now >= t)
        && (!gate.busy || loop_queues_behind_busy(state, gate.authority))
}
pub fn release_dropped_queued_tick(
    state: &LoopState,
    now: f64,
    pending: &[String],
    running: bool,
    abandon_if_owned: impl FnOnce(&str) -> bool,
) -> bool {
    let d = state.as_value();
    let Some(key) = d["queued_turn"].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let age = now - d["last_fired_at"].as_f64().unwrap_or(now);
    if running
        || d["awaiting_response"] != true
        || !age.is_finite()
        || age <= QUEUED_TICK_GRACE_SECONDS
        || pending
            .iter()
            .any(|id| claim_of_identity(id).as_deref() == Some(key))
    {
        return false;
    }
    abandon_if_owned(key)
}

crate::native::inputs::fields! {
    @module result_inputs;
    AgentResult {
        final_response || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        profile,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Captured {
        result,
    }
    Decision {
        continuation_prompt || "",
        message || "",
        should_continue,
    }
}

crate::native::inputs::checks! {
    Decision {
        has_should_continue ["should_continue"] truthy,
    }
    Route {
        has_chat_id ["chat_id"] truthy,
        has_platform ["platform"] truthy,
    }
}
