//! Local managed-worker protocol. The host owns transport, admission and execution.
use crate::gateway::{
    session_managed_worker::{policy_if_managed, worker_turn_scope, ManagedWorker, Scope},
    session_policy::decode,
    session_runtime_workers::RuntimeWorkers,
    session_tool_events::{bounded_args, bounded_result},
};
use serde_json::{json, Value};
use std::{
    io::{BufRead, Read},
    path::{Path, PathBuf},
    time::Instant,
};
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
pub const ACTIVITY_FRAME_SECONDS: f64 = 30.;
const INVALID: &str = "invalid_managed_worker_bootstrap";
const BAD_RESULT: &str = "invalid_worker_result";
type Checked<T> = Result<T, &'static str>;

pub fn read_frame(input: &mut impl BufRead) -> Checked<Value> {
    let mut line = Vec::new();
    let n = input
        .take(MAX_FRAME as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|_| "managed_worker_pipe_closed")?;
    if n == 0 {
        return Err("managed_worker_pipe_closed");
    }
    if n > MAX_FRAME || !line.ends_with(b"\n") {
        return Err("managed_worker_frame_too_large");
    }
    let frame: Value = serde_json::from_slice(&line).map_err(|_| "invalid_managed_worker_frame")?;
    if !frame.is_object() {
        return Err("invalid_managed_worker_frame");
    }
    Ok(frame)
}
pub fn encode_frame(frame: &Value) -> Checked<Vec<u8>> {
    if !frame.is_object() {
        return Err("invalid_managed_worker_frame");
    }
    let mut bytes = serde_json::to_vec(frame).map_err(|_| "invalid_managed_worker_frame")?;
    bytes.push(b'\n');
    if bytes.len() > MAX_FRAME {
        return Err("managed_worker_frame_too_large");
    }
    Ok(bytes)
}
pub fn outbox_dir(home: &Path, id: &str) -> Checked<PathBuf> {
    let name = id.replace(':', "-");
    if name.is_empty()
        || name.len() > 200
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("invalid_execution_id");
    }
    Ok(home.join("worker-outboxes").join(name))
}
pub fn activity_interval(wedge_timeout: f64) -> f64 {
    if wedge_timeout <= 0. || !wedge_timeout.is_finite() {
        ACTIVITY_FRAME_SECONDS
    } else {
        (wedge_timeout / 4.).clamp(0.05, ACTIVITY_FRAME_SECONDS)
    }
}
pub fn activity_frame_interval(frame: &Value) -> Option<f64> {
    decode(&frame["policy"], "request_json").ok()?["activity_frames_v1"]["interval"]
        .as_f64()
        .filter(|s| s.is_finite() && *s > 0.)
}
pub fn forward_activity(idle: Option<f64>, interval: f64) -> Option<Value> {
    (interval.is_finite() && interval > 0. && idle.is_some_and(|s| s >= 0. && s < interval))
        .then(|| json!({"type":"activity"}))
}
const RESULT_FIELDS: &[&str] = &[
    "final_response",
    "failed",
    "interrupted",
    "completed",
    "partial",
    "error",
    "turn_exit_reason",
    "api_calls",
    "model",
    "provider",
    "prompt_tokens",
    "completion_tokens",
    "total_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "failure_reason",
    "session_id",
    "requested_model",
    "served_model",
    "_turn_input_tokens",
    "_turn_output_tokens",
    "failure_retryable",
    "failure_resets_at",
    "tools_may_have_run",
    "refused_turn_boundary_row_id",
    "pending_steer",
    "silence_turn_id",
];
pub fn result_frame(result: &Value) -> Value {
    let mut receipt = json!({});
    for &key in RESULT_FIELDS {
        if let Some(value) = result.get(key).filter(|v| !v.is_object() && !v.is_array()) {
            receipt[key] = match value {
                Value::String(s) if !matches!(key, "final_response" | "pending_steer") => {
                    s.chars().take(4096).collect::<String>().into()
                }
                _ => value.clone(),
            };
        }
    }
    receipt
}
pub fn accept_result(result: &Value) -> Checked<(Value, Value)> {
    if !result["final_response"].is_string()
        || result_frame(result) != *result
        || !(result["pending_steer"].is_null() || result["pending_steer"].is_string())
        || !result["silence_turn_id"].is_null()
            && result["silence_turn_id"].as_str().is_none_or(str::is_empty)
    {
        return Err(BAD_RESULT);
    }
    encode_frame(result)?;
    let mut accepted = result.as_object().ok_or(BAD_RESULT)?.clone();
    if result["pending_steer"]
        .as_str()
        .unwrap_or_default()
        .is_empty()
    {
        accepted.remove("pending_steer");
    }
    for key in [
        "failed",
        "completed",
        "partial",
        "interrupted",
        "tools_may_have_run",
        "failure_retryable",
    ] {
        if !result[key].is_null() && !result[key].is_boolean() {
            return Err(BAD_RESULT);
        }
    }
    for key in [
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
        "_turn_input_tokens",
        "_turn_output_tokens",
        "api_calls",
    ] {
        if !result[key].is_null() && !result[key].is_u64() {
            return Err(BAD_RESULT);
        }
    }
    let mut take = |k: &str| accepted.remove(k).and_then(|v| v.as_u64());
    let turn_in = take("_turn_input_tokens");
    let turn_out = take("_turn_output_tokens");
    let incoming = take("prompt_tokens");
    let outgoing = take("completion_tokens");
    if incoming.is_none() && outgoing.is_none() {
        return Ok((Value::Object(accepted), json!({})));
    }
    let input = turn_in.or(incoming).unwrap_or(0);
    let output = turn_out.or(outgoing).unwrap_or(0);
    let total = input.checked_add(output).ok_or(BAD_RESULT)?;
    accepted.insert("input_tokens".into(), json!(incoming.unwrap_or(0)));
    accepted.insert("output_tokens".into(), json!(outgoing.unwrap_or(0)));
    Ok((
        Value::Object(accepted),
        json!({"input_tokens":input,"output_tokens":output,"total_tokens":total}),
    ))
}
pub fn tool_frame(
    call: &str,
    name: &str,
    redacted_args: &Value,
    redacted_result: Option<(&Value, bool)>,
) -> Value {
    let mut frame = json!({"tool_call_id":call,"name":if name.is_empty(){"tool"}else{name},"args":bounded_args(redacted_args)});
    if let Some((value, failed)) = redacted_result {
        frame["is_error"] = json!(failed);
        frame["result"] = json!(bounded_result(value, failed));
    }
    frame
}
/// Only a host-attested local assignment can bind the frozen policy in a fresh worker.
/// Neither credentials nor an authorization bypass may be supplied in a bootstrap frame.
pub fn bind_worker_policy(
    frame: &Value,
    expected: &Scope,
    home: &Path,
    epoch: u64,
    attest: impl FnOnce(&Scope, u64, &Value) -> bool,
) -> Checked<()> {
    encode_frame(frame)?;
    let fields = frame.as_object().ok_or(INVALID)?;
    let scope = &frame["scope"];
    let policy = &frame["policy"];
    let safe = frame["safe_mode"].as_bool().ok_or(INVALID)?;
    let ignore = frame["ignore_user_config"].as_bool().ok_or(INVALID)?;
    if fields.keys().any(|s| {
        !matches!(
            s.as_str(),
            "version"
                | "home"
                | "scope"
                | "policy"
                | "route"
                | "text"
                | "user_id"
                | "chat_id"
                | "safe_mode"
                | "ignore_user_config"
        )
    }) || frame["version"] != 1
        || !home.is_absolute()
        || home.to_str().is_none()
        || frame["home"].as_str() != home.to_str()
        || scope["profile_id"] != frame["home"]
        || frame["route"] != expected.route
        || scope["generation"] != expected.generation
        || scope["execution_id"] != expected.execution_id
        || scope["session_id"] != expected.session_id
        || scope["pid"] != expected.pid
        || expected.pid != i64::from(std::process::id())
        || scope["epoch"] != epoch
        || scope["birth"].is_null()
        || scope.as_object().is_none_or(|m| m.len() != 7)
        || ["text", "route", "user_id", "chat_id"]
            .iter()
            .any(|k| !frame[*k].is_string())
        || (safe && !ignore)
        || policy["ignore_user_config"].as_bool().unwrap_or(false) != ignore
        || policy["safe_mode"].as_bool().unwrap_or(false) != safe
        || !policy_if_managed(policy)?
    {
        return Err(INVALID);
    }
    worker_turn_scope(frame)?;
    let config = decode(policy, "config_json")?;
    if !attest(expected, epoch, frame) {
        return Err("stale_generation");
    }
    super::safe_worker_policy::bind(&config, safe, ignore)
}
pub struct Admission {
    worker: ManagedWorker,
    scope: Scope,
    epoch: u64,
    stopping: bool,
}
impl Admission {
    pub fn attach(
        runtime: &RuntimeWorkers,
        scope: Scope,
        epoch: u64,
        now: Instant,
        attest: impl FnOnce(&Scope, u64) -> bool,
    ) -> Checked<Self> {
        let worker = ManagedWorker::attach(runtime, scope.clone(), now, |s| attest(s, epoch))?;
        Ok(Self {
            worker,
            scope,
            epoch,
            stopping: false,
        })
    }
    pub fn adopt(
        &mut self,
        next_epoch: u64,
        reattached: impl FnOnce(&Scope, u64) -> bool,
    ) -> Checked<()> {
        if self.stopping || next_epoch <= self.epoch || !reattached(&self.scope, next_epoch) {
            return Err("stale_owner");
        }
        self.epoch = next_epoch;
        Ok(())
    }
    pub fn accept(
        &mut self,
        frame: &Value,
        at: Instant,
        verify: impl FnOnce(&Scope, u64) -> bool,
    ) -> Checked<Option<Value>> {
        if !verify(&self.scope, self.epoch) {
            return Err("stale_owner");
        }
        encode_frame(frame)?;
        let sid = &self.scope.session_id;
        self.worker.accept_frame(&self.scope, frame, at, |value| {
            if value
                .get("session_id")
                .is_some_and(|v| v.as_str() != Some(sid.as_str()))
            {
                return Err(BAD_RESULT);
            }
            let (result, usage) = accept_result(value)?;
            Ok(json!({"result":result,"usage":usage}))
        })
    }
    pub fn stop(
        &mut self,
        now: Instant,
        reason: &str,
        verify: impl FnOnce(&Scope, u64) -> bool,
    ) -> Checked<bool> {
        if !verify(&self.scope, self.epoch) {
            return Err("stale_owner");
        }
        let changed = self.worker.interrupt_managed(&self.scope, now, reason)?;
        self.stopping = true;
        Ok(changed)
    }
    pub fn timeout(&self, now: Instant, idle: std::time::Duration) -> Option<&'static str> {
        self.worker.timeout(now, idle)
    }
    /// The durable writer must compare the epoch and generation atomically with publication.
    pub fn finish(
        &mut self,
        commit: impl FnOnce(&Scope, u64, &Value, Option<&str>) -> Checked<()>,
    ) -> Checked<Value> {
        let epoch = self.epoch;
        let result = self.worker.finish(&self.scope, |scope, body, cause| {
            commit(scope, epoch, body, cause)
        })?;
        self.stopping = true;
        Ok(result)
    }
}
pub const ORDERED_APPROVAL_FRAME_FIELDS: &[&str] = &[
    "request_id",
    "command",
    "description",
    "allow_session",
    "allow_permanent",
    "smart_denied",
    "edit",
    "runs_on",
    "boundary",
    "why",
    "effect",
    "kind",
    "jobs",
    "optional",
    "file_diff",
];

crate::native::patterns::compiled!(OUTBOX_NAME_PATTERN, r#"\A(?:[A-Za-z0-9_-]{1,200})\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        failed,
        final_response,
        interrupted,
        pending_steer => "",
        silence_turn_id,
    }
}

pub const ORPHAN_GRACE_SECONDS: usize = 10;
pub const DELEGATION_DRAIN_SECONDS: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Adopted {
        owner_epoch,
    }
    Asked {
        interval,
    }
    Data {
        request_id,
    }
    Entry {
        choices,
        multi_select,
        qid,
        question,
    }
    Frame {
        args,
        chat_id,
        home,
        ignore_user_config,
        is_error,
        name,
        policy,
        prompt_id,
        route,
        safe_mode,
        scope,
        text,
        type_field ["type"],
        user_id,
        value,
        version,
    }
    Media {
        media_urls,
    }
    Result {
        silence_turn_id,
    }
    Scope {
        epoch,
        execution_id,
        generation,
        pid,
        profile_id,
        session_id,
    }
    State {
        answer,
        event,
    }
    Usage {
        input_tokens,
        output_tokens,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Frame {
        attachments_v1 ["attachments_v1"],
        detach_v1 ["detach_v1"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        interrupted_or_failed ["interrupted", "failed"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Accepted {
        pending_steer,
    }
    Asked {
        interval,
    }
}

crate::native::inputs::edits! {
    Accepted {
        pop_completion_tokens remove ["completion_tokens"] => null,
        pop_pending_steer remove ["pending_steer"] => null,
        pop_prompt_tokens remove ["prompt_tokens"] => null,
        pop_turn_input_tokens remove ["_turn_input_tokens"] => null,
        pop_turn_output_tokens remove ["_turn_output_tokens"] => null,
    }
    Frame {
        pop_include remove ["include"] => null,
    }
}

crate::native::inputs::assign! {
    Frame {
        set_args ["args"],
        set_is_error ["is_error"],
        set_result ["result"],
    }
    Reply {
        set_outcome ["outcome"],
    }
    Result {
        set_final_response ["final_response"] => "",
        set_preapproved_skipped ["preapproved_skipped"],
        set_turn_input_tokens ["_turn_input_tokens"],
        set_turn_output_tokens ["_turn_output_tokens"],
    }
    Scope {
        set_epoch ["epoch"],
    }
    State {
        set_answer ["answer"],
    }
    Usage {
        set_total_tokens ["total_tokens"],
    }
}

crate::native::inputs::checks! {
    Accepted {
        has_pending_steer ["pending_steer"] truthy,
    }
    Result {
        final_response_is_null ["final_response"] eq => null,
        has_failed ["failed"] truthy,
        silence_turn_id_is_not_null ["silence_turn_id"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_and_usage() {
        let v = json!({"final_response":"完了","prompt_tokens":6,"completion_tokens":4,"_turn_input_tokens":2});
        let bytes = encode_frame(&v).unwrap();
        assert_eq!(read_frame(&mut bytes.as_slice()).unwrap(), v);
        assert_eq!(accept_result(&v).unwrap().1["total_tokens"], 6);
        assert!(read_frame(&mut "{}".as_bytes()).is_err());
        assert!(outbox_dir(Path::new("profile"), "../x").is_err());
        assert_eq!(activity_interval(0.1), 0.05);
    }
    #[test]
    fn fenced_publication() {
        let runtime = RuntimeWorkers::default();
        let now = Instant::now();
        let scope = Scope {
            session_id: "s".into(),
            route: "r".into(),
            execution_id: "e".into(),
            generation: 1,
            pid: 42,
        };
        let mut h = Admission::attach(&runtime, scope.clone(), 1, now, |_, _| true).unwrap();
        assert!(Admission::attach(&runtime, scope, 1, now, |_, _| true).is_err());
        h.accept(&json!({"type":"ready","pid":42}), now, |_, _| true)
            .unwrap();
        h.adopt(2, |_, _| true).unwrap();
        let done = json!({"type":"result","result":{"final_response":"ok"}});
        assert!(h.accept(&done, now, |_, epoch| epoch == 1).is_err());
        h.accept(&done, now, |_, epoch| epoch == 2).unwrap();
        assert!(h.finish(|_, _, _, _| Err("conflict")).is_err());
        assert!(h
            .finish(|_, epoch, _, _| if epoch == 2 { Ok(()) } else { Err("stale") })
            .is_ok());
    }
}
