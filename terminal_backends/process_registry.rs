//! Background sessions with explicit, host-verified process identity and I/O.
use crate::tools::{
    process_registry_access::{resolve_actionable, session_action_allowed, Caller},
    process_registry_awaiting::{drained_for, CompletionQueue, Held},
    process_registry_handoff::Parent,
    process_registry_stdin::{self as stdin, InputKind, LineAttrs, PtyInput},
    process_registry_wait_policy::{Delivery, WaitPolicy},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
pub type RegistryResult<T> = Result<T, &'static str>;
pub const MAX_OUTPUT_CHARS: usize = 200_000;
pub const MAX_PROCESSES: usize = 64;
pub const FINISHED_TTL_SECONDS: u64 = 1800;
pub fn format_uptime_short(seconds: i64) -> String {
    let n = seconds.max(0);
    if n < 60 {
        format!("{n}s")
    } else if n < 3600 {
        format!("{}m {}s", n / 60, n % 60)
    } else {
        format!("{}h {}m", n / 3600, n / 60 % 60)
    }
}
fn tail(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let start = s
        .char_indices()
        .rev()
        .nth(n.saturating_sub(1))
        .map_or(0, |p| p.0);
    &s[start..]
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProcessKey {
    pub id: String,
    pub pid: Option<u32>,
    /// Host generation or kernel start time. A pid alone never authorizes signalling.
    pub generation: u64,
}
#[derive(Clone)]
pub struct Exit {
    pub code: Option<i32>,
    pub reason: String,
    pub source: Option<String>,
}
#[derive(Clone)]
pub struct Checkpoint {
    pub key: ProcessKey,
    pub owner: Caller,
    pub task_id: String,
    pub command: String,
    pub started_at: u64,
    pub total_output_chars: u64,
    pub output: String,
    pub exit: Option<Exit>,
    pub notify_on_complete: bool,
    pub consumed: bool,
    pub handoff_note: Option<String>,
    pub input: InputKind,
}
pub type ProcessSession = Checkpoint;
impl Checkpoint {
    pub fn running(&self) -> bool {
        self.exit.is_none()
    }
    pub fn status(&self, now: u64) -> Value {
        let mut v = json!({"status":if self.running(){"running"}else{"exited"},"session_id":self.key.id,"command":self.command,"pid":self.key.pid,
            "uptime_seconds":now.saturating_sub(self.started_at),"output_preview":tail(&self.output,1000)});
        if let Some(e) = &self.exit {
            v["exit_code"] = json!(e.code);
            v["completion_reason"] = json!(e.reason);
            v["termination_source"] = json!(e.source);
        }
        v
    }
}
pub struct Start<'a> {
    pub command: &'a str,
    pub cwd: Option<&'a str>,
    pub pty: bool,
    pub notify_on_complete: bool,
}
pub enum Operation<'a> {
    Spawn(&'a Start<'a>),
    Poll(&'a ProcessKey),
    Log(&'a ProcessKey),
    Wait(&'a ProcessKey, Duration),
    Write(&'a ProcessKey, &'a [u8]),
    Close(&'a ProcessKey, u8),
    Kill(&'a ProcessKey),
    Handoff {
        key: &'a ProcessKey,
        parent: &'a Parent,
        note: &'a str,
    },
    Restore,
    List,
    Drain,
}
pub struct Update {
    pub key: ProcessKey,
    /// Incremental text already sanitized across read boundaries by the host.
    pub output: String,
    /// Set only after all output has drained.
    pub exit: Option<Exit>,
    pub interrupted: bool,
}
/// Implemented by a trusted host. Caller, parent, sandbox and continuation data
/// must originate from the host, never from the model's process arguments.
/// Every effect must revalidate the full process key atomically with dispatch.
pub trait ProcessHost {
    fn authorize(&mut self, caller: &Caller, op: Operation<'_>) -> RegistryResult<()>;
    fn redact(&self, text: &str) -> String;
    fn now(&self) -> u64;
    fn max_wait(&self) -> Duration;
    fn is_continuation(&self, _original: &str, _current: &str) -> bool {
        false
    }
    fn live_parent(&self, _child: &Caller) -> Option<Parent> {
        None
    }
    /// Verify the live parent again and persist the ownership change and child cap atomically.
    fn commit_handoff(
        &mut self,
        _child: &Caller,
        _generation: &str,
        _count: usize,
        _next: &Checkpoint,
    ) -> RegistryResult<()> {
        Err("handoff unsupported")
    }
    fn spawn(
        &mut self,
        caller: &Caller,
        request: &Start<'_>,
    ) -> RegistryResult<(ProcessKey, String, InputKind)>;
    fn update(&mut self, key: &ProcessKey, wait: Duration) -> RegistryResult<Update>;
    fn write(&mut self, key: &ProcessKey, data: &[u8]) -> RegistryResult<usize>;
    fn close(&mut self, key: &ProcessKey, eofs: u8) -> RegistryResult<()>;
    fn kill(&mut self, key: &ProcessKey) -> RegistryResult<()>;
    fn line_attrs(&self, _key: &ProcessKey) -> Option<LineAttrs> {
        None
    }
    fn windows_pty(&self) -> bool {
        cfg!(windows)
    }
    fn save(&mut self, row: &Checkpoint) -> RegistryResult<()>;
    /// Authenticated snapshots only. Verify live generation and reject stale/reused PIDs.
    fn recover(&mut self, caller: &Caller) -> RegistryResult<Vec<Checkpoint>>;
    fn delivery(&mut self, _caller: &Caller, _row: &Checkpoint) -> Delivery {
        Delivery::default()
    }
    fn arm_notice(&mut self, _row: &Checkpoint) -> RegistryResult<()> {
        Err("notification route unavailable")
    }
}
pub struct ProcessRegistry<H: ProcessHost> {
    pub(crate) host: H,
    pub(crate) rows: BTreeMap<String, Checkpoint>,
    pub(crate) handoffs: BTreeMap<(String, String, String), usize>,
    pub(crate) wait_policy: WaitPolicy,
    input: BTreeMap<String, PtyInput>,
    queue: CompletionQueue,
    policy_enabled: bool,
}
fn valid_key(k: &ProcessKey) -> bool {
    k.generation > 0
        && k.pid != Some(0)
        && k.id.strip_prefix("proc_").is_some_and(|s| {
            (4..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
        })
}
impl<H: ProcessHost> ProcessRegistry<H> {
    pub fn new(host: H, config: &Value) -> Self {
        Self {
            host,
            rows: BTreeMap::new(),
            handoffs: BTreeMap::new(),
            wait_policy: WaitPolicy::default(),
            input: BTreeMap::new(),
            queue: CompletionQueue::default(),
            policy_enabled: config["terminal"]["process_wait_auto_notify"] != false,
        }
    }
    pub(crate) fn resolve(&self, caller: &Caller, id: &str) -> RegistryResult<String> {
        resolve_actionable(&self.host, &self.rows, id, caller).ok_or("not_found")
    }
    fn prune(&mut self) {
        let now = self.host.now();
        let mut candidates: Vec<_> = self
            .rows
            .iter()
            .filter(|(_, r)| !r.running() && (!r.notify_on_complete || r.consumed))
            .map(|(id, r)| (r.started_at, id.clone()))
            .collect();
        candidates.sort();
        for (start, id) in candidates {
            if self.rows.len() < MAX_PROCESSES && now.saturating_sub(start) <= FINISHED_TTL_SECONDS
            {
                break;
            }
            self.rows.remove(&id);
            self.wait_policy.forget(&id);
            self.input.remove(&id);
        }
    }
    pub fn spawn(&mut self, caller: &Caller, request: Start<'_>) -> RegistryResult<String> {
        if !caller.identified() || request.command.trim().is_empty() {
            return Err("invalid process request");
        }
        self.host.authorize(caller, Operation::Spawn(&request))?;
        self.prune();
        if self.rows.len() >= MAX_PROCESSES {
            return Err("process capacity exhausted");
        }
        let (key, task_id, input) = self.host.spawn(caller, &request)?;
        if !valid_key(&key) || self.rows.contains_key(&key.id) {
            return Err("host supplied invalid process key");
        }
        let id = key.id.clone();
        let row = Checkpoint {
            key,
            owner: caller.clone(),
            task_id,
            command: self.host.redact(request.command),
            started_at: self.host.now(),
            total_output_chars: 0,
            output: String::new(),
            exit: None,
            notify_on_complete: request.notify_on_complete,
            consumed: false,
            handoff_note: None,
            input,
        };
        self.rows.insert(id.clone(), row);
        self.host
            .save(&self.rows[&id])
            .map_err(|_| "process started but checkpoint failed; inspect list before retry")?;
        Ok(id)
    }
    pub fn restore(&mut self, caller: &Caller) -> RegistryResult<usize> {
        if !caller.identified() {
            return Err("not_found");
        }
        self.host.authorize(caller, Operation::Restore)?;
        let mut seen = BTreeSet::new();
        let mut staged = vec![];
        for mut row in self.host.recover(caller)? {
            if !valid_key(&row.key) || !session_action_allowed(&self.host, &row, caller) {
                return Err("invalid recovery record");
            }
            if self.rows.contains_key(&row.key.id) {
                continue;
            }
            if !seen.insert(row.key.id.clone()) || self.rows.len() + staged.len() >= MAX_PROCESSES {
                return Err("conflicting recovery records");
            }
            row.input = InputKind::Detached;
            row.command = self.host.redact(&row.command);
            row.output = tail(&self.host.redact(&row.output), MAX_OUTPUT_CHARS).into();
            staged.push(row);
        }
        let count = staged.len();
        for row in staged {
            if !row.running() && row.notify_on_complete && !row.consumed {
                self.publish(&row, true)
            }
            self.rows.insert(row.key.id.clone(), row);
        }
        Ok(count)
    }
    pub(super) fn publish(&self, row: &Checkpoint, restored: bool) {
        let mut event = row.status(self.host.now());
        event["type"] = json!("completion");
        event["session_key"] = json!(row.owner.session_key);
        event["task_id"] = json!(row.task_id);
        event["owner_task_id"] = json!(row.owner.task_id);
        event["sandbox_key"] = json!(row.owner.sandbox_key);
        event["handoff_note"] = json!(row.handoff_note);
        event["started_at"] = json!(row.started_at);
        event["output"] = json!(tail(&row.output, 4000));
        event["restored"] = json!(restored);
        self.queue.put(event)
    }
    pub(super) fn refresh(&mut self, id: &str, wait: Duration) -> RegistryResult<bool> {
        let row = self.rows.get_mut(id).ok_or("not_found")?;
        if !row.running() {
            return Ok(false);
        }
        let update = self.host.update(&row.key, wait)?;
        if update.key != row.key {
            return Err("not_found");
        }
        row.total_output_chars = row
            .total_output_chars
            .saturating_add(update.output.chars().count() as u64);
        row.output.push_str(&self.host.redact(&update.output));
        if row.output.len() > MAX_OUTPUT_CHARS {
            row.output = tail(&row.output, MAX_OUTPUT_CHARS).to_owned();
        }
        if let Some(mut exit) = update.exit {
            exit.reason = self.host.redact(&exit.reason);
            exit.source = exit.source.map(|v| self.host.redact(&v));
            row.exit = Some(exit);
            row.input = InputKind::Closed;
            self.input.remove(id);
            self.wait_policy.forget(id);
        }
        let persisted = self.host.save(row);
        if !self.rows[id].running() && self.rows[id].notify_on_complete {
            self.publish(&self.rows[id], false)
        }
        persisted?;
        Ok(update.interrupted)
    }
    fn guidance(
        &mut self,
        caller: &Caller,
        id: &str,
        action: &str,
        result: &mut Value,
    ) -> RegistryResult<()> {
        if !self.policy_enabled {
            return Ok(());
        }
        let row = self.rows.get_mut(id).ok_or("not_found")?;
        if !row.running() {
            return Ok(());
        }
        let delivery = self.host.delivery(caller, row);
        let mut next = result.clone();
        if self
            .wait_policy
            .apply_wait_poll_policy(action, row, &mut next, caller, delivery)
        {
            let mut updated = row.clone();
            updated.notify_on_complete = true;
            if self.host.arm_notice(&updated).is_err() {
                return Ok(());
            }
            row.notify_on_complete = true;
            self.host.save(row)?;
        }
        *result = next;
        Ok(())
    }
    pub fn poll(
        &mut self,
        caller: &Caller,
        session_id: &str,
        acknowledge: bool,
    ) -> RegistryResult<Value> {
        let id = self.resolve(caller, session_id)?;
        self.host
            .authorize(caller, Operation::Poll(&self.rows[&id].key))?;
        self.refresh(&id, Duration::ZERO)?;
        let mut result = self.rows[&id].status(self.host.now());
        if acknowledge && !self.rows[&id].running() {
            self.consume(&id)?;
        }
        self.guidance(caller, &id, "poll", &mut result)?;
        Ok(result)
    }
    fn consume(&mut self, id: &str) -> RegistryResult<()> {
        let row = self.rows.get_mut(id).ok_or("not_found")?;
        if row.running() || row.consumed {
            return Ok(());
        }
        row.consumed = true;
        if let Err(e) = self.host.save(row) {
            row.consumed = false;
            return Err(e);
        }
        drop(drained_for(&self.queue, || {}, |v| v["session_id"] == id));
        Ok(())
    }
    /// Confirm durable receipt after a held batch has been delivered.
    pub fn acknowledge_completion(
        &mut self,
        caller: &Caller,
        session_id: &str,
    ) -> RegistryResult<()> {
        let id = self.resolve(caller, session_id)?;
        self.host
            .authorize(caller, Operation::Poll(&self.rows[&id].key))?;
        if self.rows[&id].running() {
            return Err("process still running");
        }
        self.consume(&id)
    }
    pub fn read_log(
        &mut self,
        caller: &Caller,
        session_id: &str,
        offset: Option<usize>,
        limit: usize,
    ) -> RegistryResult<Value> {
        let id = self.resolve(caller, session_id)?;
        self.host
            .authorize(caller, Operation::Log(&self.rows[&id].key))?;
        self.refresh(&id, Duration::ZERO)?;
        let row = &self.rows[&id];
        let lines: Vec<_> = row.output.lines().collect();
        let total = lines.len();
        let start = offset
            .unwrap_or_else(|| total.saturating_sub(limit))
            .min(total);
        let end = start.saturating_add(limit).min(total);
        let mut result = row.status(self.host.now());
        result["output"] = json!(lines[start..end].join("\n"));
        result["total_lines"] = json!(total);
        result["offset"] = json!(start);
        result["returned_lines"] = json!(end - start);
        if !row.running() && end == total && (start < end || total == 0) {
            self.consume(&id)?
        }
        Ok(result)
    }
    pub fn wait(
        &mut self,
        caller: &Caller,
        session_id: &str,
        timeout: Option<Duration>,
    ) -> RegistryResult<Value> {
        let id = self.resolve(caller, session_id)?;
        let max = self.host.max_wait();
        let requested = timeout.unwrap_or(max);
        let limit = requested.min(max);
        if limit.is_zero() {
            return Err("timeout must be positive");
        }
        self.host
            .authorize(caller, Operation::Wait(&self.rows[&id].key, limit))?;
        let start = Instant::now();
        let mut interrupted = false;
        while self.rows[&id].running() {
            let remaining = limit.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                break;
            }
            let tick = Instant::now();
            interrupted = self.refresh(&id, remaining.min(Duration::from_secs(1)))?;
            if interrupted || !self.rows[&id].running() {
                break;
            }
            if tick.elapsed() < Duration::from_millis(5) {
                std::thread::sleep(
                    Duration::from_millis(5).min(limit.saturating_sub(start.elapsed())),
                )
            }
        }
        let row = &self.rows[&id];
        let mut result = row.status(self.host.now());
        result["output"] = json!(tail(&row.output, if row.running() { 1000 } else { 4000 }));
        if !row.running() {
            self.consume(&id)?;
            return Ok(result);
        }
        result["process_running"] = json!(true);
        if interrupted {
            result["status"] = json!("interrupted");
            result["note"] = json!("Wait interrupted. The process is still running.");
        } else {
            result["status"] = json!("timeout");
            let clamp = if limit < requested {
                format!(
                    "Requested wait of {}s was clamped to configured limit of {}s. ",
                    requested.as_secs(),
                    limit.as_secs()
                )
            } else {
                String::new()
            };
            result["timeout_note"] = json!(format!(
                "{clamp}Wait window of {}s elapsed. The process is still running.",
                limit.as_secs()
            ));
        }
        self.guidance(caller, &id, "wait", &mut result)?;
        Ok(result)
    }
    pub fn write_stdin(
        &mut self,
        caller: &Caller,
        session_id: &str,
        data: &[u8],
        submit: bool,
    ) -> RegistryResult<usize> {
        let id = self.resolve(caller, session_id)?;
        let row = &self.rows[&id];
        if !row.running() {
            return Err(stdin::already_exited_error());
        }
        if !matches!(row.input, InputKind::Pty | InputKind::Pipe) {
            return Err(stdin::stdin_unavailable_error(row.input));
        }
        let raw = if submit {
            stdin::submit_bytes(data, row.input, self.host.windows_pty())
        } else {
            data.to_vec()
        };
        self.host
            .authorize(caller, Operation::Write(&row.key, &raw))?;
        let n = self.host.write(&row.key, &raw)?;
        if n > raw.len() {
            return Err("invalid host write count");
        }
        if row.input == InputKind::Pty {
            let attrs = self.host.line_attrs(&row.key);
            self.input
                .entry(id)
                .or_default()
                .record_write(&raw[..n], attrs.as_ref());
        }
        Ok(n)
    }
    pub fn submit_stdin(
        &mut self,
        caller: &Caller,
        id: &str,
        data: &[u8],
    ) -> RegistryResult<usize> {
        self.write_stdin(caller, id, data, true)
    }
    pub fn close_stdin(&mut self, caller: &Caller, session_id: &str) -> RegistryResult<()> {
        let id = self.resolve(caller, session_id)?;
        let row = self.rows.get_mut(&id).ok_or("not_found")?;
        if !row.running() {
            return Err(stdin::already_exited_error());
        }
        let eofs = match row.input {
            InputKind::Pty => self.input.get(&id).map_or(1, |s| {
                s.eofs_needed(self.host.line_attrs(&row.key).as_ref())
            }),
            InputKind::Pipe => 0,
            other => return Err(stdin::stdin_unavailable_error(other)),
        };
        self.host
            .authorize(caller, Operation::Close(&row.key, eofs))?;
        self.host.close(&row.key, eofs)?;
        self.input.remove(&id);
        row.input = InputKind::Closed;
        self.host.save(row)
    }
    pub fn kill_process(&mut self, caller: &Caller, session_id: &str) -> RegistryResult<()> {
        let id = self.resolve(caller, session_id)?;
        let row = &self.rows[&id];
        if !row.running() {
            return Err(stdin::already_exited_error());
        }
        self.host.authorize(caller, Operation::Kill(&row.key))?;
        self.host.kill(&row.key)
    }
    /// Project only caller-visible rows without polling, writing or draining notifications.
    pub(crate) fn visible_checkpoints<'a>(
        &'a mut self,
        caller: &'a Caller,
    ) -> RegistryResult<impl Iterator<Item = &'a Checkpoint>> {
        if !caller.identified() {
            return Err("not_found");
        }
        self.host.authorize(caller, Operation::List)?;
        Ok(self
            .rows
            .values()
            .filter(|r| session_action_allowed(&self.host, r, caller)))
    }

    /// A UI selection is an exact key. A short tool alias or a replacement
    /// process with the same display id must never inherit an earlier selection.
    pub(crate) fn stop_selected(
        &mut self,
        caller: &Caller,
        key: &ProcessKey,
        explicit: bool,
    ) -> RegistryResult<Value> {
        let row = self
            .rows
            .get(&key.id)
            .filter(|r| r.key == *key && session_action_allowed(&self.host, r, caller))
            .ok_or("process_not_found")?;
        self.host.authorize(caller, Operation::Kill(key))?;
        let output = if explicit {
            super::process_registry_results::completion_output(&self.host, row)
        } else {
            Value::Null
        };
        if row.running() {
            self.host.kill(key)?;
            return Ok(
                json!({"status":"killed","session_id":key.id,"command":row.command,
                "termination_source":if explicit{"process.kill"}else{"process.stop"},"output":output["output"]}),
            );
        }
        let exit = row.exit.as_ref().ok_or("process_not_found")?;
        let result = json!({"status":"already_exited","session_id":key.id,"command":row.command,"output":output["output"],
            "exit_code":exit.code,"completion_reason":exit.reason,"termination_source":exit.source});
        if explicit {
            self.consume(&key.id)?;
        }
        Ok(result)
    }
    pub fn list_sessions(&mut self, caller: &Caller) -> RegistryResult<Vec<Value>> {
        if !caller.identified() {
            return Err("not_found");
        }
        self.host.authorize(caller, Operation::List)?;
        let now = self.host.now();
        Ok(self
            .rows
            .values()
            .filter(|r| session_action_allowed(&self.host, r, caller))
            .map(|r| r.status(now))
            .collect())
    }
    /// Explicitly pump notices from a host event loop. No background task or inference is started here.
    pub fn drain_notifications(&mut self, caller: &Caller) -> RegistryResult<Held<'_>> {
        if !caller.identified() {
            return Err("not_found");
        }
        self.host.authorize(caller, Operation::Drain)?;
        let allowed: BTreeSet<_> = self
            .rows
            .iter()
            .filter(|(_, r)| {
                r.notify_on_complete
                    && !r.consumed
                    && session_action_allowed(&self.host, r, caller)
                    && (r.owner.session_key.is_empty()
                        || r.owner.session_key == caller.session_key
                        || self
                            .host
                            .is_continuation(&r.owner.session_key, &caller.session_key))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in &allowed {
            if self.rows[id].running() {
                self.refresh(id, Duration::ZERO)?;
            }
        }
        Ok(drained_for(
            &self.queue,
            || {},
            |evt| {
                evt["session_id"]
                    .as_str()
                    .is_some_and(|id| allowed.contains(id))
            },
        ))
    }
}

pub const ORDERED_WATCHER_ROUTE_KEYS: &[&str] = &[
    "platform",
    "chat_id",
    "user_id",
    "user_name",
    "thread_id",
    "message_id",
    "private_to",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        command || "",
        cwd_fallback || {},
        exit_code,
        output => "",
        returncode,
        session_id || "",
        task_id || "",
    }
}

pub const WATCH_MIN_INTERVAL_SECONDS: usize = 15;
pub const WATCH_STRIKE_LIMIT: usize = 3;
pub const WATCH_LIFETIME_MAX_HITS: usize = 8;
pub const HEARTBEAT_MIN_SECONDS: usize = 60;
pub const HEARTBEAT_TICK_SECONDS: usize = 5;
pub const FINAL_DRAIN_MAX_CHARS: usize = 1 << 20;
pub const READER_FINAL_DRAIN_WAIT_SECONDS: f64 = 1.0;
pub const WATCH_GLOBAL_MAX_PER_WINDOW: usize = 15;
pub const WATCH_GLOBAL_WINDOW_SECONDS: usize = 10;
pub const WATCH_GLOBAL_COOLDOWN_SECONDS: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Evt {
        owner_task_id,
        restored,
        task_id || "",
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Evt {
        owner_task_id_or_task_id ["owner_task_id", "task_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Evt {
        origin_ui_session_id,
        session_id => "",
        session_key || "",
    }
}

crate::native::inputs::edits! {
    PtyEnv {
        setdefault_git_pager insert ["GIT_PAGER"] => "cat",
        setdefault_pager insert ["PAGER"] => "cat",
    }
}

crate::native::inputs::assign! {
    Entry {
        set_completion_reason ["completion_reason"],
        set_detached ["detached"] => true,
        set_exit_code ["exit_code"],
        set_exited_at ["exited_at"],
        set_notify_on_complete ["notify_on_complete"] => true,
        set_persist_on_release ["persist_on_release"] => true,
        set_session_scoped ["session_scoped"] => true,
        set_wsl_chain ["wsl_chain"] => true,
        set_wsl_note ["wsl_note"],
    }
    Result {
        set_command ["command"],
        set_completion_handoff ["completion_handoff"],
        set_scope_stop_failed ["scope_stop_failed"],
        set_timeout_note ["timeout_note"],
    }
}

crate::native::inputs::checks! {
    Evt {
        type_is_async_delegation ["type"] eq => "async_delegation",
        type_is_completion ["type"] eq => "completion",
    }
}

crate::native::inputs::normalized! {
    Result {
        output_strip ["output"] trim false false => "",
    }
}
