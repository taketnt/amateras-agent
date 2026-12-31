use super::{
    tool_attempts::Attempts,
    tool_guardrails::{toolguard_note, toolguard_synthetic_result},
    turn_tool_validation::{validate_tool_calls, Slot},
};
use crate::{
    persistence::sqlite::conversation::sessions::Store,
    session_rules::turns::coalesce_tool_call_id, Agent,
};
use serde_json::{json, Value};

pub fn stage_tool_call_message(msg: &mut Value) {
    let text = msg["content"].as_str().unwrap_or_default().trim();
    if let Some(tag) = text.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let mut chars = tag.chars();
        if chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        {
            msg["content"] = "".into()
        }
    }
}
/// A line beside a housekeeping call may be the actual answer. Do not
/// promote narration from a failed, blocked or substantive round.
#[derive(Debug, PartialEq)]
pub(crate) enum ToolReply {
    Clear,
    Preserve,
    Answer(String),
}

fn tool_reply(msg: &Value, successful: bool) -> ToolReply {
    let Some(calls) = msg["tool_calls"]
        .as_array()
        .filter(|calls| !calls.is_empty())
    else {
        return ToolReply::Clear;
    };
    let mut housekeeping = true;
    for call in calls {
        match crate::session_rules::tool_call_entries::canonical_name(
            call["function"]["name"].as_str().unwrap_or_default(),
        ) {
            "todo_list" | "memory" | "skill_manage" | "session_search" => {}
            "setup_beat" => housekeeping = false,
            _ => return ToolReply::Clear,
        }
    }
    if !successful {
        return ToolReply::Clear;
    }
    let visible =
        super::think_scrubber::strip_think_blocks(msg["content"].as_str().unwrap_or_default());
    match visible.trim() {
        "" if housekeeping => ToolReply::Preserve,
        "" => ToolReply::Clear,
        text => ToolReply::Answer(text.to_owned()),
    }
}

pub(crate) fn run_tool_round(
    agent: &mut Agent,
    mut msg: Value,
    slots: Vec<Slot>,
    mut store: Option<&mut Store>,
) -> Result<ToolReply, String> {
    stage_tool_call_message(&mut msg);
    let calls = msg["tool_calls"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("missing tool batch")?;
    validate_tool_calls(calls)?;
    if calls.len() != slots.len() {
        return Err("mismatched tool validation slots".into());
    }
    let mut attempts = Attempts::new(calls);
    let seq = agent.history.len();
    agent.history.push(msg.clone());
    if let Some(db) = store.as_deref_mut() {
        db.flush(agent, "calling")?
    }
    if agent.registered.is_some() {
        let n = calls.len();
        let success = RegisteredRound {
            agent,
            db: store,
            calls,
            slots,
            attempts,
            seq,
            halted: false,
            stop: None,
            started: vec![false; n],
            finished: vec![false; n],
            blocked: vec![false; n],
            not_started: vec![false; n],
            notes: vec![String::new(); n],
            successful: true,
            save_error: None,
        }
        .execute()?;
        return Ok(tool_reply(&msg, success));
    }
    let control = agent.interrupts.clone();
    let mut halted = false;
    let mut successful = true;
    for (slot, (c, action)) in calls.iter().zip(slots).enumerate() {
        let id = coalesce_tool_call_id(c);
        let function = &c["function"];
        let name = crate::session_rules::tool_call_entries::canonical_name(
            function["name"].as_str().unwrap_or_default(),
        );
        agent.tool_tally.count_attempt();
        let mut blocked = false;
        let mut entered = false;
        let mut result = match action {
            Slot::Reject(reason) => {
                agent.tool_tally.count_not_started();
                reason.to_string()
            }
            Slot::Run(_) if halted || control.is_interrupt_requested() => {
                agent.tool_tally.count_not_started();
                json!({"error":"turn stopped","executed":false}).to_string()
            }
            Slot::Run(args) => {
                let before = agent.guardrails.before_call(name, &args);
                if !before.allows_execution() {
                    blocked = true;
                    halted = before.should_halt();
                    toolguard_synthetic_result(&before)
                } else {
                    let dispatched = crate::tools::calls::dispatch(agent, function, || {
                        attempts.record(
                            id,
                            || control.is_interrupt_requested(),
                            || {
                                if let Some(db) = store.as_deref_mut() {
                                    db.record_dispatch(seq, slot, c)?
                                }
                                Ok(())
                            },
                        )?;
                        entered = true;
                        Ok(())
                    });
                    match dispatched {
                        Err(e) => {
                            agent.tool_tally.count_not_started();
                            halted = true;
                            e.to_string()
                        }
                        Ok(value) => {
                            blocked = !entered;
                            let ok =
                                entered && value["error"].is_null() && value["executed"] != false;
                            successful &= ok;
                            agent.turn_summary.record_tool(name, &value, !ok);
                            let mut raw = value.to_string();
                            let after = agent.guardrails.after_call(name, &args, Some(&raw), None);
                            halted = after.should_halt();
                            for note in [&before, &after] {
                                if matches!(note.action, "warn" | "halt")
                                    && !note.message.is_empty()
                                {
                                    raw.push_str("\n\n");
                                    raw.push_str(&toolguard_note(note));
                                }
                            }
                            raw
                        }
                    }
                }
            }
        };
        successful &= entered && !blocked;
        agent.tool_tally.note_result(name, blocked, &result);
        let mut row = json!({"role":"tool","tool_call_id":id});
        row["content"] = Value::String(std::mem::take(&mut result));
        agent.history.push(row);
        if let Some(db) = store.as_deref_mut() {
            let phase = if slot + 1 < calls.len() {
                "calling"
            } else if halted || control.is_interrupt_requested() {
                "stopped"
            } else {
                "results"
            };
            if let Err(err) = db.flush(agent, phase) {
                agent.tool_tally.note_unsaved_round();
                return Err(err);
            }
        }
    }
    attempts.close();
    if control.is_interrupt_requested() {
        return Err("turn interrupted".into());
    }
    if halted {
        return Err("tool round stopped".into());
    }
    Ok(tool_reply(&msg, successful))
}

use super::{
    tool_batch_publication::{PublicationHost, Slot as Outcome},
    tool_dispatch_helpers::AdmissionPolicy,
    tool_executor::{execute_with_timeouts, Admission, ExecutionHost, StopReason},
    tool_executor_deadline::ToolTimeouts,
};
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    tools::{
        registry::{Names, Owner, Selection, ToolRegistry},
        schemas::{get_tool_definitions, BuildOptions},
    },
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

type CancelCallback = Box<dyn FnMut(&[String]) + Send>;
/// An immutable selection and its approval scope travel together. Replace
/// the entire binding when the session or host's available tools change.
pub struct RegisteredTools {
    registry: ToolRegistry,
    ctx: ApprovalContext,
    gate: ScopedGate,
    selection: Selection,
    names: Names,
    definitions: Arc<[Value]>,
    cwd: PathBuf,
    limits: ToolTimeouts,
    image_limit: usize,
    parallel: Names,
    cancel: Option<CancelCallback>,
}
impl RegisteredTools {
    pub fn new(
        mut registry: ToolRegistry,
        ctx: ApprovalContext,
        gate: ScopedGate,
        mut options: BuildOptions,
        cwd: &Path,
    ) -> Result<Self, &'static str> {
        if !cwd.is_absolute() || !cwd.is_dir() {
            return Err("invalid tool workspace");
        }
        if ctx.session_key.trim().is_empty() || !gate.matches_session(&ctx.session_key) {
            return Err("invalid approval scope");
        }
        // A generic local handler cannot perform an MCP server's separate authorization.
        for (name, entry) in registry.get_all_entries(&ctx.session_key) {
            if matches!(entry.owner, Owner::Mcp { .. }) {
                options.dropped.insert(name);
            }
        }
        options.skip_tool_search_assembly = true;
        let defs = get_tool_definitions(&mut registry, &ctx, &options, &())?;
        let names = defs.selection.names();
        Ok(Self {
            registry,
            ctx,
            gate,
            names,
            selection: defs.selection,
            definitions: defs.tools.into(),
            cwd: cwd.canonicalize().map_err(|_| "invalid tool workspace")?,
            limits: ToolTimeouts::default(),
            image_limit: 4,
            parallel: Names::new(),
            cancel: None,
        })
    }
    pub fn with_limits(mut self, config: &Value, legacy: Option<&str>) -> Self {
        self.limits = ToolTimeouts::from_config(config, legacy);
        self.image_limit = super::tool_executor::image_parallel_limit(config);
        self
    }
    /// Restricts parallel scheduling further than the planner. A durable
    /// session always records the next call after the previous result.
    pub fn with_parallel_tools(mut self, names: Names) -> Self {
        self.parallel = names.intersection(&self.names).cloned().collect();
        self
    }
    pub fn on_cancel(mut self, callback: impl FnMut(&[String]) + Send + 'static) -> Self {
        self.cancel = Some(Box::new(callback));
        self
    }
    pub fn definitions(&self) -> &[Value] {
        &self.definitions
    }
    pub(crate) fn definitions_arc(&self) -> Arc<[Value]> {
        self.definitions.clone()
    }
    pub(crate) fn names(&self) -> &Names {
        &self.names
    }
    pub(crate) fn session(&self) -> &str {
        &self.ctx.session_key
    }
}

struct RegisteredRound<'a, 'db> {
    agent: &'a mut Agent,
    db: Option<&'db mut Store>,
    calls: &'a [Value],
    slots: Vec<Slot>,
    attempts: Attempts,
    seq: usize,
    halted: bool,
    stop: Option<StopReason>,
    started: Vec<bool>,
    finished: Vec<bool>,
    blocked: Vec<bool>,
    not_started: Vec<bool>,
    notes: Vec<String>,
    successful: bool,
    save_error: Option<String>,
}
fn outcome(id: &str, body: String, blocked: bool) -> Outcome {
    Outcome {
        row: json!({"role":"tool","tool_call_id":id,"content":body}),
        display: Value::Null,
        facts: Value::Null,
        duration: 0.,
        observation: (!blocked).then_some(Value::Null),
        subdir_hints: String::new(),
        notices: String::new(),
        blocked,
        risk: None,
    }
}
fn refusal(id: &str, raw: String) -> Admission {
    Admission::Refused(Box::new(outcome(id, raw, true)))
}
fn reason_body(reason: String) -> String {
    let mut body = serde_json::from_str::<Value>(&reason)
        .ok()
        .filter(|v| v.is_object())
        .unwrap_or_else(|| json!({"error":"tool refused"}));
    body["executed"] = false.into();
    body.to_string()
}
impl RegisteredRound<'_, '_> {
    fn tools(&self) -> &RegisteredTools {
        self.agent.registered.as_ref().expect("registered round")
    }
    fn execute(mut self) -> Result<bool, String> {
        let limits = self.tools().limits;
        let cwd = self.tools().cwd.clone();
        let mut rows = vec![];
        // Never consult a declaration or a path classifier on rejected
        // arguments. The rejection still occupies its original position.
        let mut scheduled = self.calls.to_vec();
        for (call, slot) in scheduled.iter_mut().zip(&self.slots) {
            if matches!(slot, Slot::Reject(_)) {
                call["function"] = json!({"name":"\0rejected","arguments":"{}"});
            }
        }
        let result = execute_with_timeouts(
            &mut self,
            &scheduled,
            &mut rows,
            &cwd,
            String::new(),
            limits,
        );
        self.attempts.close();
        for (i, row) in rows.iter().enumerate() {
            let name = self.calls[i]["function"]["name"]
                .as_str()
                .unwrap_or_default();
            self.agent.tool_tally.count_attempt();
            if self.not_started[i] {
                self.agent.tool_tally.count_not_started()
            } else {
                self.agent.tool_tally.note_result(
                    name,
                    self.blocked[i],
                    row["content"].as_str().unwrap_or_default(),
                )
            }
        }
        let base = self.seq + 1;
        let saved = self.agent.history.len() - base;
        self.agent.history.extend(rows.into_iter().skip(saved));
        let interrupted = self.agent.interrupts.is_interrupt_requested();
        let stopped = interrupted || self.halted || result.is_err();
        if self.save_error.is_none() && self.stop != Some(StopReason::Persistence) {
            if let Some(db) = self.db.as_deref_mut() {
                self.save_error = db
                    .flush(self.agent, if stopped { "stopped" } else { "results" })
                    .err()
            }
        }
        if let Some(e) = self.save_error {
            self.agent.tool_tally.note_unsaved_round();
            return Err(e);
        }
        if interrupted {
            return Err("turn interrupted".into());
        }
        if self.halted {
            return Err("tool round stopped".into());
        }
        result?;
        Ok(self.successful)
    }
}
impl AdmissionPolicy for RegisteredRound<'_, '_> {
    fn context_engine(&self, name: &str) -> bool {
        self.db.is_some() || !self.tools().parallel.contains(name)
    }
}
impl ExecutionHost for RegisteredRound<'_, '_> {
    fn deadline_registry(&self) -> Option<(&ToolRegistry, &str)> {
        Some((&self.tools().registry, self.tools().session()))
    }
    fn image_limit(&self) -> Option<usize> {
        Some(self.tools().image_limit)
    }
    fn interrupted(&self) -> bool {
        self.halted || self.agent.interrupts.is_interrupt_requested()
    }
    fn stopped(&mut self, reason: StopReason, started: &[bool]) {
        self.stop = Some(reason);
        self.started.copy_from_slice(started);
    }
    fn cancel_pending(&mut self) {
        let ids: Vec<String> = self
            .calls
            .iter()
            .enumerate()
            .filter(|(i, _)| self.started[*i] && !self.finished[*i])
            .map(|(_, call)| coalesce_tool_call_id(call).into())
            .collect();
        if !ids.is_empty() {
            if let Some(cancel) = self
                .agent
                .registered
                .as_mut()
                .and_then(|r| r.cancel.as_mut())
            {
                cancel(&ids)
            }
        }
    }
    fn admit(
        &mut self,
        i: usize,
        _: &Value,
        args: &Value,
        deadline: Option<Instant>,
    ) -> Result<Admission, String> {
        let call = &self.calls[i];
        let id = coalesce_tool_call_id(call);
        let name = call["function"]["name"]
            .as_str()
            .ok_or("missing tool name")?;
        match &self.slots[i] {
            Slot::Reject(error) => {
                self.not_started[i] = true;
                return Ok(refusal(id, error.to_string()));
            }
            Slot::Run(verified) if verified != args => return Err("tool arguments changed".into()),
            Slot::Run(_) => {}
        }
        let before = self.agent.guardrails.before_call(name, args);
        if !before.allows_execution() {
            self.halted = before.should_halt();
            return Ok(refusal(id, toolguard_synthetic_result(&before)));
        }
        if before.action == "warn" && !before.message.is_empty() {
            self.notes[i] = toolguard_note(&before)
        }
        let tools = self.agent.registered.as_mut().ok_or("missing tool scope")?;
        let mut ctx = tools.ctx.clone();
        ctx.tool_call_id = id.into();
        let work = match tools.registry.prepare_dispatch(
            &ctx,
            &mut tools.gate,
            &tools.selection,
            name,
            args,
            |checked| self.agent.approvals.authorize(name, checked),
        ) {
            Ok(work) => work,
            Err(reason) => return Ok(refusal(id, reason_body(reason))),
        };
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err("tool admission expired".into());
        }
        let control = self.agent.interrupts.clone();
        if let Err(e) = self.attempts.record(
            id,
            || control.is_interrupt_requested(),
            || {
                if let Some(db) = self.db.as_deref_mut() {
                    db.record_dispatch(self.seq, i, call)?
                }
                Ok(())
            },
        ) {
            self.halted = true;
            self.not_started[i] = true;
            return Ok(refusal(id, e.to_string()));
        }
        let id = id.to_owned();
        Ok(Admission::Authorized(Box::new(move || {
            let start = Instant::now();
            let mut result = outcome(&id, work(), false);
            result.duration = start.elapsed().as_secs_f64();
            result
        })))
    }
}
impl PublicationHost for RegisteredRound<'_, '_> {
    fn unfinished(&mut self, i: usize, _: bool) -> Outcome {
        let started = self.started[i];
        let message = match self.stop {
            Some(StopReason::Deadline) => "tool timeout",
            Some(StopReason::Worker) => "tool worker failed",
            _ => "tool execution stopped",
        };
        let mut body = json!({"error":message});
        if !started {
            body["executed"] = false.into();
            self.not_started[i] = true
        }
        let mut result = outcome(
            coalesce_tool_call_id(&self.calls[i]),
            body.to_string(),
            !started,
        );
        result.observation = None;
        result.row["effect_disposition"] = json!(if started { "unknown" } else { "none" });
        result
    }
    fn tag_turn_row(&mut self, _: &mut Value, _: &str) {}
    fn flush(&mut self, rows: &mut [Value], ahead: &mut [(usize, &mut Value)]) -> bool {
        let Some(db) = self.db.as_deref_mut() else {
            return true;
        };
        if !ahead.is_empty() {
            self.save_error = Some("out-of-order durable tool result".into());
            return false;
        }
        let n = self.agent.history.len() - self.seq - 1;
        self.agent.history.extend_from_slice(&rows[n..]);
        self.save_error = db.flush(self.agent, "calling").err();
        self.save_error.is_none()
    }
    fn observe(&mut self, i: usize, slot: &Outcome) -> Result<Option<Value>, &'static str> {
        let Slot::Run(args) = &self.slots[i] else {
            return Ok(None);
        };
        let name = self.calls[i]["function"]["name"]
            .as_str()
            .ok_or("missing name")?;
        let raw = slot.row["content"].as_str().ok_or("missing tool content")?;
        let parsed = serde_json::from_str::<Value>(raw).unwrap_or(Value::Null);
        let failed = crate::tools::results::has_failure_marker(raw)
            || parsed["executed"] == false
            || !parsed["error"].is_null();
        self.successful &= !failed;
        self.agent.turn_summary.record_tool(name, &parsed, failed);
        let after = self
            .agent
            .guardrails
            .after_call(name, args, Some(raw), Some(failed));
        self.halted |= after.should_halt();
        let mut content = raw.to_owned();
        let note = if matches!(after.action, "warn" | "halt") && !after.message.is_empty() {
            toolguard_note(&after)
        } else {
            String::new()
        };
        for n in [&self.notes[i], &note] {
            if !n.is_empty() {
                content.push_str("\n\n");
                content.push_str(n)
            }
        }
        Ok((content != raw).then_some(Value::String(content)))
    }
    fn emit_complete(&mut self, i: usize, _: &Value, _: Option<&Value>, blocked: bool) {
        self.finished[i] = true;
        self.blocked[i] = blocked;
        self.successful &= !blocked;
    }
    fn sync_rewritten(&mut self, _: &Value, _: &Value) -> bool {
        false
    }
    fn release_replaced(&mut self, _: &Value, _: &Value) {}
    fn abandon_gate(&mut self) {
        self.attempts.close()
    }
    fn print_console(&mut self, _: usize, _: f64, _: &Value) {}
}
#[cfg(test)]
mod empty_tool_reply_tests {
    use super::*;
    fn row(names: &[&str], text: &str) -> Value {
        let calls: Vec<_> = names
            .iter()
            .map(|name| json!({"function":{"name":name}}))
            .collect();
        json!({"role":"assistant","content":text,"tool_calls":calls})
    }
    #[test]
    fn all_housekeeping_tools_can_supply_reply() {
        for name in [
            "todo",
            "todo_list",
            "memory",
            "session_search",
            "skill_manage",
            "setup_beat",
        ] {
            assert_eq!(
                tool_reply(&row(&[name], " ok "), true),
                ToolReply::Answer("ok".into())
            );
        }
    }
    #[test]
    fn mixed_batches_are_not_answers() {
        assert_eq!(
            tool_reply(&row(&["todo", "run"], "I will inspect"), true),
            ToolReply::Clear
        );
        assert_eq!(tool_reply(&row(&[], "done"), true), ToolReply::Clear);
    }
    #[test]
    fn unsuccessful_batch_clears_old_answer() {
        assert_eq!(
            tool_reply(&row(&["todo_list"], "Done."), false),
            ToolReply::Clear
        );
    }
    #[test]
    fn empty_housekeeping_preserves_prior_line() {
        assert_eq!(
            tool_reply(&row(&["memory"], "<think>hidden</think>"), true),
            ToolReply::Preserve
        );
        assert_eq!(
            tool_reply(&row(&["setup_beat"], ""), true),
            ToolReply::Clear
        );
    }
    #[test]
    fn visible_part_only() {
        assert_eq!(
            tool_reply(
                &row(&["memory", "todo_list"], "<think>hidden</think>answer"),
                true
            ),
            ToolReply::Answer("answer".into())
        );
    }
}
