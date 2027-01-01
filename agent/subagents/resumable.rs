//! Checkpoint and recover an existing subagent. Planning never starts work.
use super::owner_identity::ExecutionOwner;
use crate::persistence::authority::{
    admissions::Object,
    subagents::{
        SubagentLedger, SubagentRecord, SubagentState as State, SubagentWrite, GATEWAY_SHUTDOWN,
    },
};
use serde_json::{json, Value};

pub fn classify(
    entry: &Value,
    cause: Option<&str>,
    now: f64,
) -> (State, Option<&'static str>, Option<f64>) {
    match entry["status"].as_str() {
        Some("completed") if entry["exit_reason"] == "completed" => {
            return (State::Completed, None, None)
        }
        Some("interrupted") if cause != Some(GATEWAY_SHUTDOWN) => {
            return (State::Stopped, None, None)
        }
        Some("interrupted" | "unknown") => return (State::Resumable, Some("AUTO_ON_BOOT"), None),
        _ => {}
    }
    let (mode, next) = match entry["failure_reason"].as_str().unwrap_or("") {
        "rate_limit" | "upstream_rate_limit" => (
            "AUTO_AT",
            Some(entry["failure_resets_at"].as_f64().unwrap_or(now + 900.0)),
        ),
        "timeout" | "overloaded" | "server_error" => ("AUTO_AT", Some(now + 300.0)),
        "session_busy" => ("AUTO_AT", Some(now + 30.0)),
        "interpreter_shutdown" => ("AUTO_ON_BOOT", None),
        "content_policy_blocked" => ("HANDOFF", None),
        "context_overflow"
        | "payload_too_large"
        | "image_too_large"
        | "image_corrupt"
        | "thinking_signature"
        | "invalid_encrypted_content" => ("REPAIR_THEN_CONTINUE", None),
        _ => ("ON_FIX", None),
    };
    (State::Resumable, Some(mode), next)
}
fn generation(row: &SubagentRecord) -> Option<i64> {
    row.document.get("execution_generation")?.as_i64()
}
fn owned(row: &SubagentRecord, owner: &ExecutionOwner) -> bool {
    row.document.get("execution_parent").and_then(Value::as_str) == Some(owner.parent.as_str())
}
fn write_of(row: &SubagentRecord) -> SubagentWrite {
    SubagentWrite {
        state: row.state,
        pinned: row.pinned,
        stop_cause: row.stop_cause.clone(),
        owner_pid: row.owner_pid,
        owner_started_at: row.owner_started_at,
        document: row.document.clone(),
        expires_at: row.expires_at,
    }
}
pub struct Resumable<'a> {
    ledger: &'a dyn SubagentLedger,
    owner: ExecutionOwner,
    active: &'a dyn Fn() -> Result<ExecutionOwner, String>,
    started: i64,
}
impl<'a> Resumable<'a> {
    pub fn new(
        ledger: &'a dyn SubagentLedger,
        owner: ExecutionOwner,
        active: &'a dyn Fn() -> Result<ExecutionOwner, String>,
        started: i64,
    ) -> Result<Self, String> {
        owner.verify(&active()?)?;
        if started <= 0 {
            return Err("Missing worker start time".into());
        }
        Ok(Self {
            ledger,
            owner,
            active,
            started,
        })
    }
    fn row(&self, id: &str) -> Result<Option<SubagentRecord>, String> {
        self.owner.verify(&(self.active)()?)?;
        if id.trim().is_empty() {
            return Err("Missing child identifier".into());
        }
        let row = self
            .ledger
            .get_subagent(id)
            .map_err(|_| "Cannot read subagent")?;
        if let Some(row) = &row {
            if row.subagent_id != id
                || !owned(row, &self.owner)
                || generation(row).is_none_or(|g| g <= 0 || g > self.owner.generation)
            {
                return Err("Subagent ownership mismatch".into());
            }
        }
        Ok(row)
    }
    fn put(
        &self,
        id: &str,
        write: &SubagentWrite,
        old: Option<&SubagentRecord>,
        now: f64,
    ) -> Result<(), String> {
        if !now.is_finite() {
            return Err("Invalid clock".into());
        }
        self.owner.verify(&(self.active)()?)?;
        if !self
            .ledger
            .put_subagent(id, write, old, None, Some(now))
            .map_err(|_| "Cannot persist subagent")?
        {
            return Err("Subagent changed concurrently".into());
        }
        Ok(())
    }
    fn mine(&self, row: &SubagentRecord) -> bool {
        generation(row) == Some(self.owner.generation)
            && row.owner_pid == Some(std::process::id() as i64)
            && row.owner_started_at == Some(self.started)
    }
    pub fn record_start(&self, id: &str, session: &str, cwd: &str, now: f64) -> Result<(), String> {
        let old = self.row(id)?;
        if session.trim().is_empty()
            || old
                .as_ref()
                .is_some_and(|r| r.state != State::Claimed || !self.mine(r))
        {
            return Err("Subagent start refused".into());
        }
        let mut document = old.as_ref().map(|r| r.document.clone()).unwrap_or_default();
        document.insert("execution_generation".into(), json!(self.owner.generation));
        document.insert("execution_parent".into(), json!(self.owner.parent));
        document.insert("session_id".into(), json!(session));
        document.insert("cwd".into(), json!(cwd));
        document.insert("started_at".into(), json!(now));
        let row = SubagentWrite {
            state: State::Running,
            pinned: false,
            stop_cause: None,
            owner_pid: Some(std::process::id() as i64),
            owner_started_at: Some(self.started),
            document,
            expires_at: None,
        };
        self.put(id, &row, old.as_ref(), now)
    }
    pub fn checkpoint(
        &self,
        id: &str,
        cwd: &str,
        baselines: &Object,
        now: f64,
    ) -> Result<(), String> {
        let old = self.row(id)?.ok_or("Unknown subagent")?;
        if old.state != State::Running || !self.mine(&old) {
            return Err("Stale checkpoint".into());
        }
        let mut write = write_of(&old);
        write.document.insert("cwd".into(), json!(cwd));
        write
            .document
            .insert("repo_baselines".into(), json!(baselines));
        self.put(id, &write, Some(&old), now)
    }
    fn finish(
        &self,
        old: &SubagentRecord,
        entry: &Value,
        pins: &[String],
        now: f64,
        ttl_hours: f64,
    ) -> Result<(), String> {
        let mut write = write_of(old);
        let (state, mode, next) = classify(entry, old.stop_cause.as_deref(), now);
        write.state = state;
        write.owner_pid = None;
        write.owner_started_at = None;
        write.pinned = state == State::Resumable && !pins.is_empty();
        let expiry = now + ttl_hours.max(0.0) * 3600.0;
        if !expiry.is_finite() {
            return Err("Invalid expiry".into());
        }
        write.expires_at = Some(expiry);
        let doc = &mut write.document;
        doc.insert("resume_mode".into(), json!(mode));
        doc.insert("next_attempt_at".into(), json!(next));
        doc.insert("outcome".into(), entry["status"].clone());
        doc.insert("stopped_at".into(), json!(now));
        doc.insert(
            "pin_paths".into(),
            if write.pinned { json!(pins) } else { json!([]) },
        );
        for k in ["failure_reason", "failure_resets_at", "usage_limit"] {
            doc.insert(k.into(), entry[k].clone());
        }
        if state == State::Resumable {
            doc.entry("auto_first_stopped_at").or_insert(json!(now));
        }
        if let Some(tree) = entry["worktree"].as_object() {
            doc.insert("worktree".into(), json!(tree));
        }
        self.put(&old.subagent_id, &write, Some(old), now)
    }
    pub fn record_stop(
        &self,
        id: &str,
        entry: &Value,
        pins: &[String],
        now: f64,
        ttl_hours: f64,
    ) -> Result<(), String> {
        let old = self.row(id)?.ok_or("Unknown subagent")?;
        if old.state != State::Running || !self.mine(&old) {
            return Err("Stale stop".into());
        }
        self.finish(&old, entry, pins, now, ttl_hours)
    }
    pub fn recover_abandoned(
        &self,
        id: &str,
        alive: impl Fn(i64, i64) -> Option<bool>,
        pins: &[String],
        now: f64,
    ) -> Result<(), String> {
        let old = self.row(id)?.ok_or("Unknown subagent")?;
        if !matches!(old.state, State::Running | State::Claimed)
            || alive(
                old.owner_pid.ok_or("Missing pid")?,
                old.owner_started_at.ok_or("Missing process start")?,
            ) != Some(false)
        {
            return Err("Owner may still be active".into());
        }
        let status = if old.stop_cause.as_deref() == Some(GATEWAY_SHUTDOWN) {
            "interrupted"
        } else {
            "unknown"
        };
        self.finish(&old, &json!({"status":status}), pins, now, 48.0)
    }
    pub fn claim(&self, id: &str, now: f64) -> Result<SubagentRecord, String> {
        let old = self.row(id)?.ok_or("Unknown subagent")?;
        if !matches!(
            old.state,
            State::Resumable | State::Completed | State::Stopped | State::Superseded
        ) || old.expires_at.is_some_and(|expiry| expiry <= now)
        {
            return Err("Not continuable".into());
        }
        let mut write = write_of(&old);
        write.state = State::Claimed;
        write.owner_pid = Some(std::process::id() as i64);
        write.owner_started_at = Some(self.started);
        write
            .document
            .insert("execution_generation".into(), json!(self.owner.generation));
        write
            .document
            .insert("claim_prior_state".into(), json!(old.state.as_str()));
        self.put(id, &write, Some(&old), now)?;
        Ok(old)
    }
    pub fn release_unstarted(&self, id: &str, now: f64) -> Result<(), String> {
        let old = self.row(id)?.ok_or("Unknown subagent")?;
        if old.state != State::Claimed || !self.mine(&old) {
            return Err("Unowned claim".into());
        }
        let mut write = write_of(&old);
        write.state = write
            .document
            .remove("claim_prior_state")
            .and_then(|s| s.as_str()?.parse().ok())
            .ok_or("Missing prior state")?;
        write.owner_pid = None;
        write.owner_started_at = None;
        self.put(id, &write, Some(&old), now)
    }
}

pub fn matches_finished(value: &str) -> bool {
    matches!(value, "resumable" | "completed" | "stopped" | "superseded")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        error,
        exit_reason,
        failure_resets_at,
        status,
        usage_limit,
        worktree,
    }
    Record {
        auto_first_stopped_at,
        auto_promised,
        cwd,
        owner_pid,
        owner_started_at,
        owners,
        pin_paths,
        repo_baselines || {},
        start_cwd,
        state,
        stop_cause,
        worktrees_at_start,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        cwd,
    }
}

crate::native::inputs::required! {
    Columns {
        expires_at,
        state,
    }
    Durable {
        auto,
        baselines,
        gave_up,
        lock,
        start_main,
    }
    Entry {
        worktree,
    }
    Info {
        path,
    }
    Owner {
        owner_pid,
        owner_started_at,
    }
    Record {
        expires_at,
        pin_paths,
        state,
        stopped_at,
    }
    Worktree {
        path,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        error_or_status ["error", "status"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Build {
        context,
        goal,
        route,
        toolsets,
    }
    Cancel {
        note || "its parent stopped it",
    }
    Document {
        delegation_id,
        unit_id,
    }
    Durable {
        cwd,
        db,
        gave_up,
        pending,
        promised,
        stopped,
    }
    Earlier {
        auto_attempts || 0,
        auto_off,
        start_cwd,
    }
    Entry {
        failure_reason || "",
    }
    Prev {
        auto_cancel,
        owners,
        worktree,
    }
    Worktree {
        path,
        pruned,
    }
}

crate::native::inputs::assign! {
    Durable {
        set_cwd ["cwd"],
        set_gave_up ["gave_up"],
        set_pending ["pending"],
        set_promised ["promised"] => true,
        set_stopped ["stopped"] => true,
    }
    Entry {
        set_auto_gave_up ["auto_gave_up"],
        set_auto_resume ["auto_resume"],
        set_error ["error"],
        set_resume_mode ["resume_mode"],
        set_subagent_id ["subagent_id"],
    }
    Record {
        set_auto_first_stopped_at ["auto_first_stopped_at"],
        set_auto_gave_up ["auto_gave_up"],
        set_auto_promised ["auto_promised"],
        set_pin_paths ["pin_paths"],
        set_repo_baselines ["repo_baselines"],
        set_session_id ["session_id"],
        set_worktree ["worktree"],
    }
}

crate::native::inputs::checks! {
    Durable {
        has_gave_up ["gave_up"] truthy,
        has_promised ["promised"] truthy,
        pending_is_null ["pending"] eq => null,
    }
    Record {
        has_auto_promised ["auto_promised"] truthy,
    }
}
