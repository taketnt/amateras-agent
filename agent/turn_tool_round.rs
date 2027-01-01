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
    // Scrub narration before the first durable write and before it can
    // become a housekeeping answer. Never rewrite arguments or call IDs.
    agent.reply_policy.scrub_message(&mut msg);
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
            targets: calls
                .iter()
                .map(|c| {
                    c["function"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect(),
            failed: vec![false; n],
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
        halted |= agent.check_paused().is_err();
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
                    let observer = agent.tool_observer.clone();
                    let mut start = None;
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
                        if let Some(observer) = &observer {
                            observer.started(id, name);
                            start = Some(Instant::now());
                        }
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
                            if let (Some(observer), Some(start)) = (observer, start) {
                                observer.completed(id, name, start.elapsed(), !ok);
                            }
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
        agent.plugin_notices.attach(&mut row);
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

use crate::tools::{
    calls::{result_failed, ToolHooks, ToolInvocation, ToolResponse},
    deferral::{self, AssemblyStats, SearchLedger, ToolSearchConfig},
    registry::DispatchArgs,
    tool_search_catalog::Scope,
};
/// Ordered, content-free completion metadata for host observers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub call_id: String,
    pub operation: String,
    pub via_directory: bool,
    pub state: CompletionState,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionState {
    Succeeded,
    Failed,
    Refused,
    NotStarted,
    Unknown,
}
type Observer = Box<dyn FnMut(&Completion) + Send>;
type Preview = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
type Job = Box<dyn FnOnce() -> String + Send>;
struct Discovery {
    config: ToolSearchConfig,
    ledger: SearchLedger,
    stats: AssemblyStats,
    preview: Preview,
    visible: Names,
}
impl Discovery {
    fn available(&self, name: &str) -> bool {
        self.visible.contains(name) && !name.starts_with("connectors__")
    }
}
impl RegisteredTools {
    /// Restrict an existing selection before exposing the local directory.
    /// The allowlist includes the three bridge operations. It cannot add
    /// an absent tool or override platform and hosted restrictions.
    pub fn with_tool_search(
        mut self,
        config: ToolSearchConfig,
        context_tokens: usize,
        visible: Names,
        preview: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Result<Self, &'static str> {
        if self.discovery.is_some() {
            return Err("tool directory already configured");
        }
        if self
            .registry
            .get_all_tool_names(self.session())
            .iter()
            .any(|n| deferral::is_bridge_tool(n))
        {
            return Err("reserved tool directory name");
        }
        let mut directory = Discovery {
            config,
            ledger: SearchLedger::default(),
            stats: AssemblyStats::default(),
            preview: Box::new(preview),
            visible,
        };
        let assembled = {
            let scope = Scope {
                registry: &self.registry,
                selection: &self.selection,
                ctx: &self.ctx,
                visible: &|_, n| directory.available(n),
                preview: &*directory.preview,
            };
            deferral::assemble(&scope, &directory.config, context_tokens)?
        };
        if assembled.stats.deferred_count != 0
            && (!self.bridge_allowed || !assembled.stats.activated)
        {
            return Err("incomplete tool directory permissions");
        }
        directory.stats = assembled.stats;
        self.names = assembled
            .tool_defs
            .iter()
            .filter_map(|v| v["function"]["name"].as_str().map(str::to_owned))
            .collect();
        self.definitions = assembled.tool_defs.into();
        self.discovery = Some(directory);
        Ok(self)
    }
    pub fn assembly_stats(&self) -> Option<&AssemblyStats> {
        self.discovery.as_ref().map(|d| &d.stats)
    }
    pub fn search_usage(&self) -> Option<deferral::SearchUsage> {
        self.discovery.as_ref().map(|d| d.ledger.usage())
    }
    pub(crate) fn begin_turn(&mut self) {
        if let Some(d) = &mut self.discovery {
            d.ledger = SearchLedger::default();
        }
    }
    /// Expiration is independent of the session identity. Recheck probes
    /// and schema overrides without silently changing the published set.
    pub(crate) fn refresh_directory(&mut self) -> Result<(), &'static str> {
        let Some(d) = &self.discovery else {
            return Ok(());
        };
        if !self.selection.current(&self.registry, &self.ctx) {
            return Err("stale tool selection");
        }
        if Instant::now() < self.selection.deadline {
            return Ok(());
        }
        let session = &self.ctx.session_key;
        let names: Names = self
            .selection
            .names()
            .into_iter()
            .filter(|n| d.available(n))
            .collect();
        let mut defs = std::collections::BTreeMap::new();
        for name in names {
            if !self.registry.available(&name, session) {
                return Err("tool directory changed");
            }
            let mut def = self
                .registry
                .definition_for(&name, session)
                .ok_or("tool directory changed")?;
            if self.selection.definitions.get(&name) != Some(&def["function"]) {
                return Err("tool schema changed");
            }
            defs.insert(name, def["function"].take());
        }
        let mut next = self.registry.select(&self.ctx, defs);
        next.toolsets = self.selection.toolsets.clone();
        if Instant::now() >= next.deadline {
            return Err("tool directory expired");
        }
        self.selection = next;
        Ok(())
    }
    fn resolve(
        &self,
        args: &Value,
    ) -> Result<crate::session_rules::tool_call_entries::Entry, Value> {
        self.resolve_with(args, None)
    }
    fn resolve_with(
        &self,
        args: &Value,
        id: Option<&str>,
    ) -> Result<crate::session_rules::tool_call_entries::Entry, Value> {
        let directory = self
            .discovery
            .as_ref()
            .filter(|d| d.stats.activated)
            .ok_or_else(|| json!({"error":"tool directory unavailable","executed":false}))?;
        let scope = Scope {
            registry: &self.registry,
            selection: &self.selection,
            ctx: &self.ctx,
            visible: &|_, n| directory.available(n),
            preview: &*directory.preview,
        };
        if let (Some(hooks), Some(call_id)) = (&self.hooks, id) {
            deferral::prepare_rewritten_call(&scope, &directory.config, args, |name, arguments| {
                hooks.rewrite(ToolInvocation {
                    session: self.session(),
                    call_id,
                    name,
                    arguments,
                    via_directory: true,
                })
            })
        } else {
            deferral::prepare_local_call(&scope, &directory.config, args)
        }
    }
    fn prepare_slot(&self, name: &mut String, args: &mut Value, id: &str) -> Result<(), Value> {
        if self.discovery.is_some() && name == "tool_call" {
            let entry = self.resolve_with(args, Some(id))?;
            *name = entry.name;
            *args = entry.arguments;
        } else if let Some(hooks) = &self.hooks {
            *args = hooks.rewrite(ToolInvocation {
                session: self.session(),
                call_id: id,
                name,
                arguments: args,
                via_directory: false,
            })?;
            if let Some(schema) = self.selection.definitions.get(name.as_str()) {
                crate::tools::arg_coercion::coerce_tool_args(
                    &schema["parameters"],
                    args,
                    schema["strict"] == true,
                );
            }
        }
        Ok(())
    }
    fn query(&mut self, ctx: &ApprovalContext, name: &str, args: &Value) -> Result<Job, String> {
        let directory = self
            .discovery
            .as_mut()
            .filter(|d| d.stats.activated)
            .ok_or("directory unavailable")?;
        let mut context = ctx.clone();
        if context.turn_id.is_empty() {
            context.turn_id = "current".into()
        }
        let scope = Scope {
            registry: &self.registry,
            selection: &self.selection,
            ctx: &context,
            visible: &|_, n| directory.available(n),
            preview: &*directory.preview,
        };
        let response = match name {
            "tool_search" => {
                let mut ledger = directory.ledger.clone();
                let result =
                    deferral::dispatch_tool_search(&scope, &directory.config, args, &mut ledger);
                if result.is_ok() {
                    directory.ledger = ledger
                }
                result
            }
            "tool_describe" => deferral::dispatch_tool_describe(&scope, &directory.config, args),
            _ => Err("unknown directory operation"),
        }
        .map_err(|message| json!({"error":message,"executed":false}).to_string())?;
        Ok(Box::new(move || response.to_string()))
    }
    fn prepare_work(
        &mut self,
        ctx: &ApprovalContext,
        original: &str,
        name: &str,
        args: &Value,
        approvals: &mut crate::approval::gate::Gate,
    ) -> Result<Job, String> {
        let denied = |e: &str| json!({"error":e,"executed":false}).to_string();
        if !self.names.contains(original) {
            return Err(denied("unselected tool"));
        }
        let mut input = if let Some(hooks) = &self.hooks {
            hooks
                .check(ToolInvocation {
                    session: self.session(),
                    call_id: &ctx.tool_call_id,
                    name,
                    arguments: args,
                    via_directory: original != name,
                })
                .map_err(denied)?;
            DispatchArgs::Normalized(args)
        } else {
            DispatchArgs::Raw(args)
        };
        if let Some(d) = &self.discovery {
            if !d.available(name) || Instant::now() >= self.selection.deadline {
                return Err(denied("tool unavailable"));
            }
            if deferral::is_bridge_tool(original) {
                if !d.stats.activated {
                    return Err(denied("directory disabled"));
                }
                if original != "tool_call" {
                    approvals.authorize(original, args).map_err(denied)?;
                    self.gate.authorize(ctx, original, args).map_err(denied)?;
                    return self.query(ctx, original, args);
                }
                // Check the wrapper and the concrete operation independently.
                let envelope = json!({"calls":[{"name":name,"arguments":args}]});
                approvals.authorize(original, &envelope).map_err(denied)?;
                self.gate
                    .authorize(ctx, original, &envelope)
                    .map_err(denied)?;
                input = DispatchArgs::Normalized(args);
            }
        }
        self.registry.prepare_dispatch(
            ctx,
            &mut self.gate,
            &self.selection,
            name,
            input,
            |checked| approvals.authorize(name, checked),
        )
    }
}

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
    discovery: Option<Discovery>,
    observer: Option<Observer>,
    hooks: Option<Arc<ToolHooks>>,
    bridge_allowed: bool,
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
            discovery: None,
            observer: None,
            hooks: None,
            bridge_allowed: crate::tools::tool_labels::BRIDGE_TOOL_NAMES
                .iter()
                .all(|&n| {
                    !options.dropped.contains(n)
                        && (!options.hosted
                            || options
                                .hosted_allowed
                                .as_ref()
                                .is_some_and(|a| a.contains(n)))
                }),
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
        self.parallel = names
            .intersection(&self.selection.names())
            .cloned()
            .collect();
        self
    }
    pub fn on_cancel(mut self, callback: impl FnMut(&[String]) + Send + 'static) -> Self {
        self.cancel = Some(Box::new(callback));
        self
    }
    /// Called once per result in transcript order. Observers cannot change
    /// authorization, tool results or persistence decisions.
    pub fn on_complete(mut self, observer: impl FnMut(&Completion) + Send + 'static) -> Self {
        self.observer = Some(Box::new(observer));
        self
    }
    pub fn with_hooks(mut self, hooks: ToolHooks) -> Self {
        self.hooks = Some(Arc::new(hooks));
        self
    }
    pub fn labels(&self, name: &str, args: &Value) -> Vec<crate::tools::tool_labels::ToolLabel> {
        let Some(d) = &self.discovery else {
            return vec![];
        };
        if !self.names.contains(name) {
            return vec![];
        }
        let scope = Scope {
            ctx: &self.ctx,
            registry: &self.registry,
            selection: &self.selection,
            visible: &|_, n| d.available(n),
            preview: &*d.preview,
        };
        if name == "tool_call" {
            let Ok(entry) = self.resolve(args) else {
                return vec![];
            };
            return crate::tools::tool_labels::label_for_tool_name(
                &scope,
                &entry.name,
                &entry.arguments,
            )
            .into_iter()
            .collect();
        }
        crate::tools::tool_labels::labels_for_call(&scope, name, args)
    }
    pub(crate) fn result_entry(&self, call: &Value) -> Option<&crate::tools::registry::ToolEntry> {
        let function = &call["function"];
        let name = function["name"].as_str()?;
        if !self.names.contains(name) {
            return None;
        }
        if name == "tool_call" && self.discovery.is_some() {
            let args = match &function["arguments"] {
                Value::String(s) => serde_json::from_str(s).ok()?,
                v => v.clone(),
            };
            // Historical arguments can predate a request rewrite. Resolve
            // only the selected identity, never replay hooks or validation.
            let d = self.discovery.as_ref()?;
            if !d.stats.activated
                || args.get("calls").is_some()
                    && (args.get("name").is_some() || args.get("arguments").is_some())
            {
                return None;
            }
            let entries =
                crate::session_rules::tool_call_entries::normalize_tool_call_entries(&args).ok()?;
            let [entry] = entries.as_slice() else {
                return None;
            };
            if !d.available(&entry.name)
                || self.names.contains(&entry.name)
                || !self.selection.definitions.contains_key(&entry.name)
            {
                return None;
            }
            self.registry.get_entry(&entry.name, self.session())
        } else {
            self.registry.get_entry(name, self.session())
        }
    }
    pub fn definitions(&self) -> &[Value] {
        &self.definitions
    }
    pub(crate) fn definitions_arc(&self) -> Arc<[Value]> {
        self.definitions.clone()
    }
    pub(crate) fn registered_names(&self) -> Names {
        self.registry.get_all_tool_names(self.session())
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
    targets: Vec<String>,
    failed: Vec<bool>,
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
        let tools = self.agent.registered.as_mut().ok_or("missing tool scope")?;
        let fresh = tools.refresh_directory();
        for (i, (call, slot)) in scheduled.iter_mut().zip(&mut self.slots).enumerate() {
            if let Err(message) = fresh {
                *slot = Slot::Reject(json!({"error":message,"executed":false}));
            } else if let Slot::Run(args) = slot {
                match tools.prepare_slot(&mut self.targets[i], args, coalesce_tool_call_id(call)) {
                    Ok(()) => {
                        call["function"] =
                            json!({"name":self.targets[i],"arguments":args.to_string()})
                    }
                    Err(e) => *slot = Slot::Reject(e),
                }
            }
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
            let name = &self.targets[i];
            if let Some(tools) = self.agent.registered.as_mut() {
                if let Some(observer) = &mut tools.observer {
                    let original = self.calls[i]["function"]["name"]
                        .as_str()
                        .unwrap_or_default();
                    let state = if self.not_started[i] {
                        CompletionState::NotStarted
                    } else if self.blocked[i] {
                        CompletionState::Refused
                    } else if row["effect_disposition"] == "unknown" || !self.finished[i] {
                        CompletionState::Unknown
                    } else if self.failed[i] {
                        CompletionState::Failed
                    } else {
                        CompletionState::Succeeded
                    };
                    let report = Completion {
                        state,
                        call_id: coalesce_tool_call_id(&self.calls[i]).into(),
                        operation: if tools.names.contains(original) {
                            name.clone()
                        } else {
                            String::new()
                        },
                        via_directory: original == "tool_call" && tools.discovery.is_some(),
                    };
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        observer(&report)
                    }));
                }
            }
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
        for mut row in rows.into_iter().skip(saved) {
            self.agent.plugin_notices.attach(&mut row);
            self.agent.history.push(row)
        }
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
        self.halted
            || self.agent.interrupts.is_interrupt_requested()
            || self.agent.check_paused().is_err()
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
        self.agent.check_paused()?;
        let call = &self.calls[i];
        let id = coalesce_tool_call_id(call);
        let original = call["function"]["name"]
            .as_str()
            .ok_or("missing tool name")?;
        let name = &self.targets[i];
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
        let work = match tools.prepare_work(&ctx, original, name, args, &mut self.agent.approvals) {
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
        let hooks = tools
            .hooks
            .clone()
            .map(|hooks| (hooks, name.clone(), args.clone(), original != name.as_str()));
        let id = id.to_owned();
        Ok(Admission::Authorized(Box::new(move || {
            let Some((hooks, operation, arguments, via_directory)) = hooks else {
                let start = Instant::now();
                let mut result = outcome(&id, work(), false);
                result.duration = start.elapsed().as_secs_f64();
                return result;
            };
            let invocation = ToolInvocation {
                session: &ctx.session_key,
                call_id: &id,
                name: &operation,
                arguments: &arguments,
                via_directory,
            };
            hooks.started(invocation);
            if control.is_interrupt_requested() || deadline.is_some_and(|t| Instant::now() >= t) {
                return outcome(
                    &id,
                    json!({"error":"cancelled before dispatch","executed":false}).to_string(),
                    true,
                );
            }
            let start = Instant::now();
            let raw = work();
            let elapsed = start.elapsed();
            let failed = result_failed(&operation, &raw);
            let replacement = hooks.completed(ToolResponse {
                invocation,
                content: &raw,
                elapsed,
                failed,
            });
            let mut result = outcome(&id, replacement.unwrap_or(raw), false);
            result.facts = json!({"failed":failed});
            result.duration = elapsed.as_secs_f64();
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
        for row in &mut rows[n..] {
            self.agent.plugin_notices.attach(row);
        }
        self.agent.history.extend_from_slice(&rows[n..]);
        self.save_error = db.flush(self.agent, "calling").err();
        self.save_error.is_none()
    }
    fn observe(&mut self, i: usize, slot: &Outcome) -> Result<Option<Value>, &'static str> {
        let Slot::Run(args) = &self.slots[i] else {
            return Ok(None);
        };
        let name = &self.targets[i];
        let raw = slot.row["content"].as_str().ok_or("missing tool content")?;
        let parsed = serde_json::from_str::<Value>(raw).unwrap_or(Value::Null);
        let failed = slot.facts["failed"] == true || result_failed(name, raw);
        self.failed[i] = failed;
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
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ToolRoundVerdict {
        action: String,
        messages: serde_json::Value,
        conversation_history: serde_json::Value,
        active_system_prompt: serde_json::Value,
        compression_attempts: serde_json::Value,
        final_response: serde_json::Value,
        failed: serde_json::Value,
        _turn_exit_reason: serde_json::Value,
        truncated_tool_call_retries: serde_json::Value,
        current_turn_user_idx: serde_json::Value,
        result: Option<std::collections::BTreeMap<String, serde_json::Value>> => null,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    PreviousMsg {
        finish_reason,
        role,
    }
}

crate::native::inputs::assign! {
    AssistantMsg {
        set_content ["content"] => "",
    }
}

crate::native::inputs::checks! {
    PreviousMsg {
        finish_reason_is_incomplete ["finish_reason"] eq => "incomplete",
        role_is_assistant ["role"] eq => "assistant",
    }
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

#[cfg(test)]
mod directory_refresh_tests {
    use super::*;
    use crate::{
        approval::gate::Choice,
        tools::{calls::handle_function_call, registry::ToolEntry},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn plugin(name: &str) -> ToolEntry {
        ToolEntry::new(
            name,
            "inventory",
            json!({"description":"inventory","parameters":{"type":"object"}}),
            Owner::Plugin("inventory".into()),
            |_| json!({"ok":true}).to_string(),
        )
    }
    fn bind(entries: Vec<ToolEntry>) -> RegisteredTools {
        let mut r = ToolRegistry::default();
        for e in entries {
            r.register(None, e, false).unwrap()
        }
        let ctx = ApprovalContext {
            session_key: "a".into(),
            platform: "cli".into(),
            ..Default::default()
        };
        let gate = ScopedGate::new(
            "a",
            &json!({"tools":{"tool_call":"allow","tool_describe":"allow","item":"allow"}}),
            |_, _, _| Choice::Deny,
        )
        .unwrap();
        let t = RegisteredTools::new(
            r,
            ctx,
            gate,
            Default::default(),
            Path::new(env!("CARGO_MANIFEST_DIR")),
        )
        .unwrap();
        let names = ["tool_call", "tool_search", "tool_describe", "item"]
            .into_iter()
            .map(str::to_string)
            .collect();
        t.with_tool_search(ToolSearchConfig::from_raw(&Value::Null), 8000, names, |s| {
            Some(s.to_string())
        })
        .unwrap()
    }
    fn changed() -> RegisteredTools {
        let mut e = plugin("item");
        let n = AtomicUsize::new(0);
        e.dynamic_schema_overrides = Some(Arc::new(
            move || json!({"description":n.fetch_add(1,Ordering::Relaxed).to_string()}),
        ));
        let mut t = bind(vec![e]);
        t.selection.deadline = Instant::now();
        t
    }
    fn envelope() -> Value {
        json!({"calls":[{"name":"item","arguments":{}}]})
    }
    #[test]
    fn expires_closed() {
        let mut t = bind(vec![plugin("item")]);
        assert!(t.resolve(&envelope()).is_ok());
        t.selection.deadline = Instant::now();
        assert!(t.resolve(&envelope()).is_err());
        assert!(t.labels("tool_call", &envelope()).is_empty());
    }
    #[test]
    fn unchanged_renews_without_widening() {
        let mut t = bind(vec![plugin("item"), plugin("private")]);
        let original = t.definitions().to_vec();
        let groups = t.selection.toolsets.clone();
        t.selection.deadline = Instant::now();
        t.refresh_directory().unwrap();
        assert!(t.selection.toolsets == groups);
        assert_eq!(t.definitions(), original);
        assert!(t.resolve(&envelope()).is_ok());
        assert!(t
            .resolve(&json!({"name":"private","arguments":{}}))
            .is_err());
        assert!(!t.selection.names().contains("private"));
    }
    #[test]
    fn no_refresh_while_current() {
        let mut e = plugin("item");
        let n = Arc::new(AtomicUsize::new(0));
        let count = n.clone();
        e.dynamic_schema_overrides = Some(Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            json!({})
        }));
        let mut t = bind(vec![e]);
        let initial = n.load(Ordering::Relaxed);
        for _ in 0..5 {
            t.refresh_directory().unwrap()
        }
        assert_eq!(n.load(Ordering::Relaxed), initial);
    }
    #[test]
    fn changed_schema_requires_rebinding() {
        let mut t = changed();
        let prior = t.definitions().to_vec();
        assert_eq!(t.refresh_directory(), Err("tool schema changed"));
        assert_eq!(t.definitions(), prior);
        assert!(t.resolve(&envelope()).is_err());
    }
    #[test]
    fn changed_registry_cannot_renew() {
        let mut t = bind(vec![plugin("item")]);
        t.registry.invalidate_check_fn_cache();
        assert_eq!(t.refresh_directory(), Err("stale tool selection"));
        assert!(t.resolve(&envelope()).is_err());
    }
    #[test]
    fn changed_identity_cannot_renew() {
        let mut t = bind(vec![plugin("item")]);
        t.ctx.session_key = "b".into();
        assert_eq!(t.refresh_directory(), Err("stale tool selection"))
    }
    #[test]
    fn changed_platform_cannot_renew() {
        let mut t = bind(vec![plugin("item")]);
        t.ctx.platform = "other".into();
        assert_eq!(t.refresh_directory(), Err("stale tool selection"))
    }
    #[test]
    fn standalone_refreshes() {
        let mut t = bind(vec![plugin("item")]);
        t.selection.deadline = Instant::now();
        let mut a = Agent::default();
        a.set_registered_tools(Some(t));
        let v = handle_function_call(&mut a, &json!({"name":"tool_call","arguments":envelope()}));
        assert_eq!(v["ok"], true);
        assert!(a.history().is_empty())
    }
    #[test]
    fn standalone_changed_schema_refused() {
        let mut a = Agent::default();
        a.set_registered_tools(Some(changed()));
        let v = handle_function_call(&mut a, &json!({"name":"tool_call","arguments":envelope()}));
        assert_eq!(v["executed"], false);
        assert!(!a.tool_tally.may_have_run());
    }
    #[test]
    fn stale_request_does_not_reach_provider() {
        struct NoRequest;
        impl crate::Provider for NoRequest {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                panic!("unexpected request")
            }
        }
        let mut a = Agent::default();
        a.set_registered_tools(Some(changed()));
        assert_eq!(
            a.turn("go", &mut NoRequest, 1).unwrap_err(),
            "tool schema changed"
        );
        assert!(!a.tool_tally.may_have_run())
    }
    #[test]
    fn old_results_can_still_be_budgeted() {
        let mut t = bind(vec![plugin("item")]);
        t.selection.deadline = Instant::now();
        let call = json!({"function":{"name":"tool_call","arguments":envelope().to_string()}});
        assert_eq!(t.result_entry(&call).unwrap().name, "item");
        assert!(t.resolve(&envelope()).is_err())
    }
    #[test]
    fn result_lookup_ignores_hidden_and_ambiguous_envelopes() {
        let t = bind(vec![plugin("item"), plugin("private")]);
        for body in [
            json!({"name":"private"}),
            json!({"name":"missing"}),
            json!({"name":"tool_call"}),
            json!({"calls":[{"name":"item"},{"name":"item"}]}),
            json!({"name":"item","calls":[{"name":"item"}]}),
            json!("invalid"),
        ] {
            let call = json!({"function":{"name":"tool_call","arguments":body}});
            assert!(t.result_entry(&call).is_none())
        }
    }
}
