//! User-requested side work. No implicit model resolution, execution or credential forwarding.
use super::{
    session_controls::{denied, fields, invalid, text, AuthorityConnection, ControlResult},
    session_runtime_workers::{RuntimeWorkers, Token, Work},
};
use crate::persistence::core::errors::AuthorityRefusal;
use serde_json::{json, Value};
pub struct SideTask {
    token: Token,
    profile: String,
    subject: String,
    session_id: String,
    generation: u64,
    event: &'static str,
    request: Value,
    abandoned: bool,
    question: Option<String>,
}
pub fn admit(
    c: &AuthorityConnection,
    p: &Value,
    method: &str,
    generation: u64,
    runtime: &RuntimeWorkers,
    prepare: impl FnOnce(&str, &str, &Value) -> ControlResult<(String, Vec<String>)>,
    approved: impl FnOnce(&str, &str, &Value) -> bool,
) -> ControlResult<SideTask> {
    let (prefix, event, key) = match method {
        "prompt.background" => ("bg", "background.complete", "text"),
        "prompt.btw" => ("btw", "btw.complete", "text"),
        "preview.restart" => ("preview", "preview.restart.complete", "url"),
        _ => return Err(invalid()),
    };
    let sid = c.session(p, "session:submit")?;
    let value = text(&p[key])?;
    let mut request = if key == "url" {
        fields(p, &["session_id", "profile", "url", "cwd", "context"])?;
        for field in ["context", "cwd"] {
            if !p[field].is_null() && !p[field].is_string() {
                return Err(invalid());
            }
        }
        if value.contains(['@', '?', '#']) || value.contains(char::is_control) {
            return Err(invalid());
        }
        json!({"url":value,"cwd":p["cwd"],"context":p["context"]})
    } else {
        fields(p, &["session_id", "profile", "text", "attachments"])?;
        if !p["attachments"].is_null() && !p["attachments"].is_array() {
            return Err(invalid());
        }
        let (expanded, files) = prepare(sid, value, &p["attachments"])?;
        json!({"text":expanded,"attachments":files})
    };
    request["method"] = json!(method);
    if !approved(c.profile(), sid, &request) {
        return Err(denied());
    }
    let token = runtime
        .track(Work::SideAgent(sid.into()))
        .map_err(|_| AuthorityRefusal::new("runtime_draining"))?;
    request["task_id"] = json!(format!("{prefix}_{:06x}", token.id()));
    Ok(SideTask {
        token,
        session_id: sid.into(),
        profile: c.profile().into(),
        subject: c.subject().into(),
        event,
        generation,
        request,
        abandoned: false,
        question: (method == "prompt.btw").then(|| value.to_owned()),
    })
}
impl SideTask {
    pub fn request(&self) -> &Value {
        &self.request
    }
    pub fn cancel(&mut self) {
        self.abandoned = true;
    }
    pub fn work_id(&self) -> u64 {
        self.token.id()
    }
    pub fn finish(
        self,
        c: &AuthorityConnection,
        generation: u64,
        public_text: &str,
    ) -> ControlResult<Option<Value>> {
        if self.abandoned || self.generation != generation {
            return Ok(None);
        }
        if self.profile != c.profile() || self.subject != c.subject() {
            return Err(denied());
        }
        c.session(&json!({"session_id":self.session_id}), "session:submit")?;
        let mut payload = json!({"task_id":self.request["task_id"],"text":public_text});
        if let Some(question) = self.question {
            payload["question"] = Value::String(question);
        }
        Ok(Some(
            json!({"session_id":self.session_id,"event_type":self.event,"payload":payload}),
        ))
    }
}

use super::{session_images::SessionMedia, session_ingress_media::private_dir};
use crate::{
    agent::side_question::{
        render_history_for_side_question, trim_snapshot_for_fork, TRANSCRIPT_CHAR_BUDGET,
    },
    tui_gateway::side_attachments::{parse_side_attachments, Captured, LocalDecoder},
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Weak,
    },
};

/// Installed by the owning runtime for one live session. No credentials
/// or model configuration are taken from the RPC parameters.
pub trait SidePolicy: Send + Sync {
    fn allows(&self, actor: &AuthorityConnection, sid: &str, method: &str) -> bool;
    fn expand(&self, _sid: &str, _text: &str) -> ControlResult<String> {
        Err(denied())
    }
    fn history(&self, _sid: &str) -> ControlResult<Vec<Value>> {
        Ok(Vec::new())
    }
}

pub struct SideQueue {
    runtime: RuntimeWorkers,
    generation: u64,
    policy: Box<dyn SidePolicy>,
    storage: PathBuf,
    byte_limit: u64,
    capacity: usize,
    waiting: VecDeque<SideJob>,
    active: HashMap<String, Weak<AtomicBool>>,
}

/// Host-owned work. Holding the job keeps the runtime's worker token
/// alive during execution, including while a cancelled worker unwinds.
pub struct SideJob {
    task: SideTask,
    stopped: Arc<AtomicBool>,
    runtime: RuntimeWorkers,
    history: Vec<Value>,
    captured: Captured,
}
impl SideJob {
    pub fn session(&self) -> &str {
        &self.task.session_id
    }
    pub fn profile(&self) -> &str {
        &self.task.profile
    }
    pub fn subject(&self) -> &str {
        &self.task.subject
    }
    pub fn id(&self) -> &str {
        self.task.request["task_id"].as_str().unwrap_or_default()
    }
    pub fn method(&self) -> &str {
        self.task.request["method"].as_str().unwrap_or_default()
    }
    pub fn cancelled(&self) -> bool {
        self.stopped.load(Ordering::Acquire) || self.runtime.stopping()
    }
    pub fn files(&self) -> ControlResult<Vec<String>> {
        self.check()?;
        self.captured.files()
    }
    pub fn history(&self) -> &[Value] {
        &self.history
    }
    pub fn fork_history(&self) -> &[Value] {
        trim_snapshot_for_fork(&self.history)
    }
    pub fn transcript(&self) -> String {
        render_history_for_side_question(&self.history, TRANSCRIPT_CHAR_BUDGET)
    }
    fn check(&self) -> ControlResult<()> {
        if self.cancelled() {
            Err(AuthorityRefusal::new("cancelled"))
        } else {
            Ok(())
        }
    }
    /// Compose on the worker, using the trusted route's declared capabilities.
    pub fn message(&self, route: &Value, decoder: &dyn LocalDecoder) -> ControlResult {
        self.check()?;
        let message = self
            .captured
            .render(text(&self.task.request["text"])?, route, decoder)?;
        self.check()?;
        Ok(message)
    }
}
impl SideQueue {
    pub fn new(
        runtime: RuntimeWorkers,
        generation: u64,
        policy: impl SidePolicy + 'static,
        storage: &Path,
        byte_limit: u64,
        capacity: usize,
    ) -> ControlResult<Self> {
        if !storage.is_absolute() || storage.to_str().is_none() || byte_limit == 0 || capacity == 0
        {
            return Err(invalid());
        }
        Ok(Self {
            runtime,
            generation,
            policy: Box::new(policy),
            storage: private_dir(storage)?,
            byte_limit,
            capacity,
            waiting: VecDeque::new(),
            active: HashMap::new(),
        })
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn pending(&self) -> usize {
        self.waiting.len()
    }
    pub fn outstanding(&self) -> usize {
        self.active
            .values()
            .filter(|v| v.strong_count() != 0)
            .count()
    }
    pub fn cancel(&mut self, id: &str) -> bool {
        let Some(signal) = self.active.get(id).and_then(Weak::upgrade) else {
            return false;
        };
        if signal.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.waiting.retain(|job| job.id() != id);
        true
    }
    fn stop_all(&mut self) {
        for signal in self.active.values().filter_map(Weak::upgrade) {
            signal.store(true, Ordering::Release)
        }
        self.waiting.clear();
        self.active.clear();
    }
    pub fn advance(&mut self, next: u64) -> ControlResult<()> {
        if next < self.generation {
            return Err(invalid());
        }
        if next != self.generation {
            self.stop_all();
            self.generation = next
        }
        Ok(())
    }
    pub(crate) fn enqueue(
        &mut self,
        c: &AuthorityConnection,
        media: Option<&SessionMedia>,
        method: &str,
        p: &Value,
    ) -> ControlResult {
        let sid = c.session(p, "session:submit")?;
        if !matches!(method, "prompt.background" | "prompt.btw") {
            return Err(invalid());
        }
        if !self.policy.allows(c, sid, method) {
            return Err(denied());
        }
        self.active.retain(|_, weak| weak.strong_count() != 0);
        if self.active.len() >= self.capacity {
            return Err(AuthorityRefusal::new("busy"));
        }
        if self.runtime.stopping() {
            return Err(AuthorityRefusal::new("runtime_draining"));
        }
        let mut captured = Captured::default();
        let task = admit(
            c,
            p,
            method,
            self.generation,
            &self.runtime,
            |sid, prompt, items| {
                let named = parse_side_attachments(items)
                    .map_err(|_| invalid())?
                    .is_some();
                let expanded = if prompt.lines().any(|line| line.starts_with("@file:")) {
                    self.policy.expand(sid, prompt)?
                } else {
                    prompt.into()
                };
                if expanded.trim().is_empty() {
                    return Err(invalid());
                }
                if named {
                    let record = media.ok_or_else(denied)?.capture_side(
                        c,
                        p,
                        &self.storage,
                        self.byte_limit,
                    )?;
                    captured = Captured::new(&self.storage, record);
                }
                Ok((expanded, captured.files()?))
            },
            |_, _, _| true,
        )?;
        let history = if method == "prompt.btw" {
            self.policy.history(sid)?
        } else {
            Vec::new()
        };
        let job = SideJob {
            task,
            stopped: Arc::new(AtomicBool::new(false)),
            runtime: self.runtime.clone(),
            history,
            captured,
        };
        let id = job.id().to_owned();
        self.active.insert(id.clone(), Arc::downgrade(&job.stopped));
        self.waiting.push_back(job);
        Ok(json!({"task_id":id}))
    }
    pub(crate) fn take(&mut self, c: &AuthorityConnection) -> ControlResult<Option<SideJob>> {
        while let Some(job) = self.waiting.pop_front() {
            if job.cancelled() {
                continue;
            }
            c.session(&json!({"session_id":job.session()}), "session:submit")?;
            if !self.policy.allows(c, job.session(), job.method()) {
                return Err(denied());
            }
            return Ok(Some(job));
        }
        Ok(None)
    }
    pub(crate) fn complete(
        &mut self,
        job: SideJob,
        c: &AuthorityConnection,
        output: &str,
    ) -> ControlResult<Option<Value>> {
        if job.cancelled() {
            return Ok(None);
        }
        // Task ids alone are insufficient across reconnects or independent runtimes.
        let signal = self
            .active
            .get(job.id())
            .and_then(Weak::upgrade)
            .ok_or_else(denied)?;
        if !Arc::ptr_eq(&signal, &job.stopped) {
            return Err(denied());
        }
        self.active.remove(job.id());
        if !self.policy.allows(c, job.session(), job.method()) {
            return Err(denied());
        }
        job.task.finish(c, self.generation, output)
    }
}
impl Drop for SideQueue {
    fn drop(&mut self) {
        self.stop_all()
    }
}
