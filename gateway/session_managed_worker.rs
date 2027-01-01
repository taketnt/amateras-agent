//! Supervise a host-attested execution without launching processes or forwarding credentials.
use super::{
    response_filters::is_machinery_display_kind,
    session_display::restore_display,
    session_policy::decode,
    session_runtime_workers::{RuntimeWorkers, Token, Work},
    session_surface::restore_surface,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const HELLO_SECONDS: u64 = 60;
pub const STOP_ACK_SECONDS: u64 = 30;
pub const LOSS_RECORD_WAIT_S: u64 = 10;
const INVALID: &str = "invalid_managed_worker_bootstrap";

pub fn policy_if_managed(policy: &Value) -> Result<bool, &'static str> {
    if policy.is_null() {
        return Ok(false);
    }
    if policy["ignore_user_config"] == true || !policy["kanban_json"].is_null() {
        return Ok(true);
    }
    if decode(policy, "config_json")?["gateway"]["managed_workers"] != true {
        return Ok(false);
    }
    let request = decode(policy, "request_json")?;
    if policy["platform"] != "cli"
        || request["provider"] != "custom"
        || !request["base_url"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty() && !s.contains(['@', '?', '#']))
    {
        return Err("unsupported_managed_policy");
    }
    Ok(true)
}

pub fn worker_turn_scope(frame: &Value) -> Result<Value, &'static str> {
    let request = decode(&frame["policy"], "request_json")?;
    let Some(turn) = request.get("turn_v1") else {
        return Ok(Value::Null);
    };
    let map = turn.as_object().ok_or(INVALID)?;
    if map.keys().any(|k| {
        !matches!(
            k.as_str(),
            "finite"
                | "unattended"
                | "yolo"
                | "amateras_launched"
                | "surface_v1"
                | "display_v1"
                | "automation_kind"
                | "preapproved"
        )
    }) || ["finite", "unattended", "yolo"]
        .iter()
        .any(|k| !turn[*k].is_boolean())
        || (turn["unattended"] == true && turn["finite"] != true)
        || turn["yolo"] == true
        || map.contains_key("preapproved")
        || turn.get("amateras_launched").is_some_and(|v| v != true)
        || turn
            .get("automation_kind")
            .is_some_and(|v| !v.as_str().is_some_and(is_machinery_display_kind))
    {
        return Err(INVALID);
    }
    if let Some(s) = turn.get("surface_v1") {
        restore_surface(s).map_err(|_| INVALID)?;
    }
    if let Some(d) = turn.get("display_v1") {
        restore_display(d).map_err(|_| INVALID)?;
    }
    Ok(turn.clone())
}

#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    pub session_id: String,
    pub route: String,
    pub execution_id: String,
    pub generation: u64,
    pub pid: i64,
}
pub struct ManagedWorker {
    scope: Scope,
    runtime: RuntimeWorkers,
    token: Option<Token>,
    started: Instant,
    last_frame: Instant,
    ready: bool,
    stop: Option<(Instant, String)>,
    pending: Option<Value>,
}
impl ManagedWorker {
    pub fn attach(
        runtime: &RuntimeWorkers,
        scope: Scope,
        now: Instant,
        verify: impl FnOnce(&Scope) -> bool,
    ) -> Result<Self, &'static str> {
        if scope.pid <= 0
            || scope.session_id.is_empty()
            || scope.route.is_empty()
            || scope.execution_id.is_empty()
            || !verify(&scope)
        {
            return Err("stale_generation");
        }
        let token = runtime.track(Work::Managed {
            sid: scope.session_id.clone(),
            route: scope.route.clone(),
            pid: scope.pid,
            last_frame: now,
        })?;
        Ok(Self {
            scope,
            runtime: runtime.clone(),
            token: Some(token),
            started: now,
            last_frame: now,
            ready: false,
            stop: None,
            pending: None,
        })
    }
    fn check(&self, scope: &Scope) -> Result<(), &'static str> {
        if &self.scope != scope || self.token.is_none() {
            return Err("stale_generation");
        }
        Ok(())
    }
    pub fn interrupt_managed(
        &mut self,
        scope: &Scope,
        now: Instant,
        cause: &str,
    ) -> Result<bool, &'static str> {
        self.check(scope)?;
        if self.stop.is_some() {
            return Ok(false);
        }
        self.stop = Some((now, cause.to_owned()));
        Ok(true)
    }
    pub fn timeout(&self, now: Instant, idle: Duration) -> Option<&'static str> {
        self.token.as_ref()?;
        if let Some((at, _)) = &self.stop {
            return (now.saturating_duration_since(*at) >= Duration::from_secs(STOP_ACK_SECONDS))
                .then_some("stop_timeout");
        }
        if !self.ready {
            return (now.saturating_duration_since(self.started)
                >= Duration::from_secs(HELLO_SECONDS))
            .then_some("hello_timeout");
        }
        (!idle.is_zero() && now.saturating_duration_since(self.last_frame) >= idle)
            .then_some("worker_stalled")
    }
    pub fn accept_frame(
        &mut self,
        current: &Scope,
        frame: &Value,
        at: Instant,
        validate_result: impl FnOnce(&Value) -> Result<Value, &'static str>,
    ) -> Result<Option<Value>, &'static str> {
        self.check(current)?;
        if let Some(reason) = self.timeout(at, Duration::ZERO) {
            return Err(reason);
        }
        if self.pending.is_some() || frame.as_object().is_none_or(|m| m.len() != 2) {
            return Err("invalid_worker_frame");
        }
        let event = match frame["type"].as_str() {
            Some("ready") if !self.ready && frame["pid"].as_i64() == Some(current.pid) => {
                self.ready = true;
                None
            }
            Some("error") if frame["reason"] == "managed_worker_failed" => {
                return Err("managed_worker_failed")
            }
            Some("delta") if self.ready && frame["text"].is_string() => {
                Some(json!({"type":"message.delta","text":frame["text"]}))
            }
            Some("result") if self.ready && frame["result"].is_object() => {
                self.pending = Some(validate_result(&frame["result"])?);
                None
            }
            _ => return Err("invalid_worker_frame"),
        };
        self.last_frame = self.last_frame.max(at);
        if let Some(token) = &self.token {
            self.runtime.note_frame(token.id(), at);
        }
        Ok(event)
    }
    /// Publish only after the generation-fenced durable finish succeeds.
    pub fn finish(
        &mut self,
        current: &Scope,
        commit: impl FnOnce(&Scope, &Value, Option<&str>) -> Result<(), &'static str>,
    ) -> Result<Value, &'static str> {
        self.check(current)?;
        let result = self.pending.as_ref().ok_or("execution_unknown")?;
        commit(current, result, self.stop.as_ref().map(|(_, s)| s.as_str()))?;
        self.token = None;
        self.pending.take().ok_or("execution_unknown")
    }
}

crate::native::failure::named! {
    ManagedExecutionUnknown: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    Request {
        base_url,
        provider,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        kind,
        request_id,
    }
    Row {
        generation,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Flags {
        preapproved,
    }
    Frame {
        data,
        type_field ["type"],
    }
    Scope {
        require_exit,
    }
}

crate::native::inputs::required! {
    Counts {
        cache_read_tokens,
        cache_write_tokens,
        input_tokens,
        output_tokens,
    }
    Frame {
        choices,
        multi_select,
        pid,
        policy,
        prompt_id,
        question,
        result,
        route,
        scope,
        text,
    }
    Hold {
        execution_id,
    }
    Live {
        command_allowlist,
    }
    Result {
        final_response,
    }
    Row {
        admission_id,
        generation,
        payload,
        principal_id,
        target_session_id,
    }
    Scope {
        birth,
        epoch,
        execution_id,
        generation,
        pid,
        session_id,
    }
    Settled {
        session_usage,
    }
    Turn {
        automation_kind,
        display_v1,
        finite,
        surface_v1,
        unattended,
        yolo,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Turn {
        automation_kind ["automation_kind"],
        display_v1 ["display_v1"],
        surface_v1 ["surface_v1"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Accepted {
        failure_reason,
        interrupted,
        refused_turn_boundary_row_id,
        turn_exit_reason,
    }
    Automation {
        display_kind,
    }
    Hold {
        stop_generation,
    }
    Live {
        command_allowlist,
    }
    Settled {
        session_usage,
    }
    Turn {
        preapproved,
    }
}

crate::native::inputs::edits! {
    Accepted {
        pop_preapproved_skipped remove ["preapproved_skipped"] => null,
        pop_refused_turn_boundary_row_id remove ["refused_turn_boundary_row_id"] => null,
    }
    Config {
        pop_command_allowlist remove ["command_allowlist"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_command_allowlist ["command_allowlist"],
    }
    Frame {
        set_detach_v1 ["detach_v1"],
    }
    Request {
        set_activity_frames_v1 ["activity_frames_v1"],
        set_construct_v1 ["construct_v1"],
        set_schedule_outcome_v1 ["schedule_outcome_v1"] => true,
        set_tool_dispatch_v1 ["tool_dispatch_v1"],
    }
    Scope {
        set_require_exit ["require_exit"] => true,
        set_stop_generation ["stop_generation"],
    }
}

crate::native::inputs::checks! {
    Accepted {
        failure_reason_is_not_content_policy_blocked ["failure_reason"] ne => "content_policy_blocked",
        has_interrupted ["interrupted"] truthy,
        turn_exit_reason_is_context_compression_timeout ["turn_exit_reason"] eq => "context_compression_timeout",
    }
    Flags {
        preapproved_is_false ["preapproved"] eq => false,
    }
    Frame {
        type_is_not_schedule_outcome ["type"] ne => "schedule_outcome",
    }
    Live {
        command_allowlist_is_not_null ["command_allowlist"] ne => null,
    }
    Request {
        provider_is_not_custom ["provider"] ne => "custom",
    }
    Turn {
        has_preapproved ["preapproved"] truthy,
    }
}
