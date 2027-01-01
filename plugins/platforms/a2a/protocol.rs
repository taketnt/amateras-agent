//! A2A 1.0 wire values and per-owner task storage.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

pub const PROTOCOL_VERSION: &str = "1.0";
pub const SUBMITTED: &str = "TASK_STATE_SUBMITTED";
pub const WORKING: &str = "TASK_STATE_WORKING";
pub const INPUT_REQUIRED: &str = "TASK_STATE_INPUT_REQUIRED";
pub const COMPLETED: &str = "TASK_STATE_COMPLETED";
pub const FAILED: &str = "TASK_STATE_FAILED";
pub const CANCELED: &str = "TASK_STATE_CANCELED";
pub const REJECTED: &str = "TASK_STATE_REJECTED";

pub fn terminal(s: &str) -> bool {
    matches!(s, COMPLETED | FAILED | CANCELED | REJECTED)
}
pub fn safe_context_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub fn message_context_id(scope: &str, msg: &str) -> String {
    let hash = Sha256::digest(format!("{scope}\0{msg}").as_bytes());
    format!("ctx-{:.16}", format!("{hash:x}"))
}
pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
pub fn text_part(s: &str) -> Value {
    json!({"text":s,"mediaType":"text/plain"})
}
pub fn text_message(role: &str, s: &str, ctx: &str, id: &str) -> Value {
    let mut m = json!({"role":role,"parts":[text_part(s)],"messageId":id});
    if !ctx.is_empty() {
        m["contextId"] = ctx.into();
    }
    m
}
pub fn extract_text(v: &Value) -> String {
    let mut parts = Vec::new();
    let msg = v.get("message").unwrap_or(v);
    for p in msg["parts"].as_array().into_iter().flatten() {
        if let Some(s) = p["text"].as_str() {
            parts.push(s.to_owned());
            continue;
        }
        let (meta, body) = if !text(&p["url"]).is_empty() {
            (p, text(&p["url"]).to_owned())
        } else if let Some(url) = p["file"]["fileWithUri"].as_str() {
            (&p["file"], url.into())
        } else if let Some(raw) = p["raw"].as_str() {
            (p, format!("{} bytes base64-encoded", raw.chars().count()))
        } else if !p["data"].is_null() {
            parts.push(format!(
                "[data ({})]\n{}",
                p["mediaType"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .unwrap_or("application/json"),
                p["data"]
            ));
            continue;
        } else {
            continue;
        };
        let name = meta["filename"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(text(&meta["name"]));
        let media = meta["mediaType"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(text(&meta["mimeType"]));
        let label = if name.is_empty() {
            "[file]".to_owned()
        } else {
            format!("[file: {name}]")
        };
        let suffix = if media.is_empty() {
            String::new()
        } else {
            format!(" ({media})")
        };
        parts.push(format!("{label} {body}{suffix}"));
    }
    parts.join("\n").trim().to_owned()
}

pub fn result(id: &Value, value: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":value})
}
pub fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
pub fn sse_data(id: &Value, event: Value) -> String {
    format!("data: {}\n\n", result(id, event))
}

pub fn skills_from_toolsets(v: &Value) -> Vec<Value> {
    let mut names: Vec<_> = if let Some(m) = v.as_object() {
        m.keys().map(String::as_str).collect()
    } else {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        return vec![
            json!({"id":"general","name":"general","description":"General-purpose conversational agent","tags":["general"]}),
        ];
    }
    names.into_iter().map(|n|{
 let mut tags=vec![n];tags.extend(v[n].as_array().into_iter().flatten().filter_map(Value::as_str).take(10));
 json!({"id":format!("toolset.{n}"),"name":n,"description":format!("Amateras '{n}' capabilities"),"tags":tags})
 }).collect()
}
pub struct AgentCard<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub url: &'a str,
    pub tenant: &'a str,
    pub skills: Vec<Value>,
    pub auth_required: bool,
    pub streaming: bool,
}
impl AgentCard<'_> {
    pub fn build(&self) -> Value {
        let mut iface =
            json!({"url":self.url,"protocolBinding":"JSONRPC","protocolVersion":PROTOCOL_VERSION});
        if !self.tenant.is_empty() {
            iface["tenant"] = self.tenant.into();
        }
        let mut card = json!({"name":self.name,"description":self.description,"url":self.url,"version":"1.0.0",
 "provider":{"organization":"Amateras Agent","url":self.url},"supportedInterfaces":[iface],
 "capabilities":{"streaming":self.streaming,"pushNotifications":false,"stateTransitionHistory":false,"extendedAgentCard":false},
 "defaultInputModes":["text/plain"],"defaultOutputModes":["text/plain"],"skills":self.skills});
        if self.auth_required {
            card["securitySchemes"] = json!({"bearer":{"type":"http","scheme":"bearer"}});
            card["security"] = json!([{"bearer":[]}]);
        }
        card
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Scope {
    pub agent: String,
    pub tenant: String,
    pub owner: String,
}
#[derive(Clone)]
pub struct Task {
    pub scope: Scope,
    pub id: String,
    pub context: String,
    pub state: &'static str,
    pub reply: String,
    pub timestamp: String,
    pub created: Instant,
}
impl Task {
    pub fn wire(&self, artifacts: bool) -> Value {
        let mut t = json!({"id":self.id,"contextId":self.context,"status":{"state":self.state,"timestamp":self.timestamp}});
        if !self.reply.is_empty() {
            t["status"]["message"] = text_message(
                "ROLE_AGENT",
                &self.reply,
                &self.context,
                &format!("{}-reply", self.id),
            );
            if artifacts && self.state == COMPLETED {
                t["artifacts"] = json!([{"artifactId":format!("{}-output",self.id),"parts":[text_part(&self.reply)]}]);
            }
        }
        t
    }
    pub fn stream(&self, id: &Value) -> String {
        let mut wire = self.wire(true);
        let mut out = sse_data(id, json!({"task":wire}));
        if let Some(a) = wire["artifacts"].as_array().and_then(|a| a.first()) {
            out += &sse_data(
                id,
                json!({"artifactUpdate":{"taskId":self.id,"contextId":self.context,"artifact":a}}),
            );
        }
        out += &sse_data(
            id,
            json!({"statusUpdate":{"taskId":self.id,"contextId":self.context,"status":wire["status"].take()}}),
        );
        out += ": done\n\n";
        out
    }
}

#[derive(Default)]
pub struct TaskStore {
    tasks: VecDeque<Task>,
    turns: HashMap<(Scope, String), (usize, Instant)>,
    requests: HashMap<String, VecDeque<Instant>>,
}
impl TaskStore {
    pub fn allow(&mut self, peer: &str, limit: usize, now: Instant) -> bool {
        self.requests.retain(|_, v| {
            v.back()
                .is_some_and(|last| now.saturating_duration_since(*last) <= Duration::from_secs(60))
        });
        let q = self.requests.entry(peer.into()).or_default();
        while q
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) > Duration::from_secs(60))
        {
            q.pop_front();
        }
        if q.len() >= limit.max(1) {
            return false;
        }
        q.push_back(now);
        true
    }
    pub fn track(&mut self, scope: &Scope, ctx: &str, now: Instant) -> usize {
        self.turns
            .retain(|_, (_, at)| now.saturating_duration_since(*at) <= Duration::from_secs(3600));
        let turn = self
            .turns
            .entry((scope.clone(), ctx.into()))
            .or_insert((0, now));
        turn.0 = turn.0.saturating_add(1);
        turn.1 = now;
        turn.0
    }
    pub fn create(&mut self, task: Task) -> bool {
        if self.tasks.iter().any(|t| t.id == task.id) {
            return false;
        }
        self.tasks.push_back(task);
        true
    }
    pub fn get(&self, scope: &Scope, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id && t.scope == *scope)
    }
    pub fn complete(
        &mut self,
        scope: &Scope,
        id: &str,
        state: &'static str,
        reply: String,
        stamp: String,
    ) -> Option<Task> {
        let task = self
            .tasks
            .iter_mut()
            .find(|t| t.id == id && t.scope == *scope && !terminal(t.state))?;
        task.state = state;
        task.reply = reply;
        task.timestamp = stamp;
        if state == CANCELED {
            self.turns.remove(&(scope.clone(), task.context.clone()));
        }
        let finished = task.clone();
        if self.tasks.iter().filter(|t| terminal(t.state)).count() > 500 {
            if let Some(i) = self.tasks.iter().position(|t| terminal(t.state)) {
                self.tasks.remove(i);
            }
        }
        Some(finished)
    }
    pub fn fail_orphans(&mut self, timeout: Duration, now: Instant, stamp: &str) -> usize {
        let lost: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| !terminal(t.state) && now.saturating_duration_since(t.created) > timeout)
            .map(|t| (t.scope.clone(), t.id.clone()))
            .collect();
        for (scope, id) in &lost {
            self.complete(
                scope,
                id,
                FAILED,
                "[task orphaned — no reply produced]".into(),
                stamp.into(),
            );
        }
        lost.len()
    }
    pub fn list(&self, scope: &Scope, p: &Value) -> Value {
        let number = |v: &Value| v.as_i64().or_else(|| v.as_str()?.parse().ok());
        let offset = number(&p["pageToken"]).unwrap_or(0).max(0) as usize;
        let limit = number(&p["pageSize"])
            .filter(|n| *n != 0)
            .unwrap_or(50)
            .clamp(1, 100) as usize;
        let ctx = text(&p["contextId"]);
        let state = p["status"].as_str().unwrap_or(text(&p["state"]));
        let rows: Vec<_> = self
            .tasks
            .iter()
            .rev()
            .filter(|t| {
                t.scope == *scope
                    && (ctx.is_empty() || t.context == ctx)
                    && (state.is_empty() || t.state == state)
            })
            .collect();
        let items: Vec<_> = rows
            .iter()
            .skip(offset)
            .take(limit)
            .map(|t| t.wire(p["includeArtifacts"] == true))
            .collect();
        let end = offset.saturating_add(limit);
        let next = if end < rows.len() {
            end.to_string()
        } else {
            String::new()
        };
        json!({"tasks":items,"nextPageToken":next,"pageSize":limit,"totalSize":rows.len()})
    }
}

use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

/// A single gateway process owns one profile. Every context starts with a
/// durable owner record. Unstamped or damaged logs cannot be adopted.
pub struct Journal {
    dir: PathBuf,
    gate: Mutex<()>,
}
impl Journal {
    pub fn open() -> Result<Self, String> {
        let dir = crate::amateras_constants::get_amateras_home()?.join("a2a_conversations");
        let mut create = fs::DirBuilder::new();
        create.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            create.mode(0o700);
        }
        create.create(&dir).map_err(|e| e.to_string())?;
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("invalid conversation directory".into());
        }
        Ok(Self {
            dir,
            gate: Mutex::new(()),
        })
    }
    fn path(&self, ctx: &str) -> Result<PathBuf, String> {
        if !safe_context_id(ctx) || ctx.len() > 240 {
            return Err("invalid context ID".into());
        }
        Ok(self.dir.join(format!("{ctx}.jsonl")))
    }
    fn read_owned(&self, scope: &Scope, ctx: &str) -> Result<BufReader<fs::File>, String> {
        let path = self.path(ctx)?;
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("expected a regular conversation file".into());
        }
        let mut reader = BufReader::new(fs::File::open(&path).map_err(|e| e.to_string())?);
        let mut first = String::new();
        reader.read_line(&mut first).map_err(|e| e.to_string())?;
        let claim: Value = serde_json::from_str(first.trim_start_matches('\u{feff}'))
            .map_err(|_| "invalid owner stamp")?;
        if claim["owner"] != scope.owner
            || claim["context_id"] != ctx
            || claim["agent"] != scope.agent
            || claim["tenant"] != scope.tenant
        {
            return Err("context belongs to another owner".into());
        }
        Ok(reader)
    }
    pub fn persist_message(
        &self,
        scope: &Scope,
        ctx: &str,
        role: &str,
        body: &str,
        task: &str,
        input_id: &str,
    ) -> Result<(), String> {
        let _guard = self.gate.lock().map_err(|_| "journal unavailable")?;
        let path = self.path(ctx)?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs_f64();
        let mut opts = OpenOptions::new();
        opts.create_new(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = match opts.open(&path) {
            Ok(mut f) => {
                let record = json!({"owner":scope.owner,"agent":scope.agent,"tenant":scope.tenant,"context_id":ctx,"ts":ts});
                writeln!(f, "{record}")
                    .and_then(|_| f.sync_data())
                    .map_err(|e| e.to_string())?;
                f
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                self.read_owned(scope, ctx)?;
                OpenOptions::new()
                    .append(true)
                    .open(path)
                    .map_err(|e| e.to_string())?
            }
            Err(e) => return Err(e.to_string()),
        };
        let mut record = json!({"role":role,"text":body,"task_id":task,"ts":ts});
        if !input_id.is_empty() {
            record["input_id"] = input_id.into();
        }
        let line = format!("{record}\n");
        file.write_all(line.as_bytes())
            .and_then(|_| file.flush())
            .map_err(|e| e.to_string())
    }
    pub fn load_conversation(
        &self,
        scope: &Scope,
        ctx: &str,
        limit: usize,
    ) -> Result<Vec<Value>, String> {
        let _guard = self.gate.lock().map_err(|_| "journal unavailable")?;
        let mut rows = VecDeque::new();
        for line in self.read_owned(scope, ctx)?.lines() {
            let line = line.map_err(|e| e.to_string())?;
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v["role"].is_string() {
                    if limit != 0 && rows.len() == limit {
                        rows.pop_front();
                    }
                    rows.push_back(v);
                }
            }
        }
        Ok(rows.into())
    }
    pub fn list_conversations(&self, scope: &Scope) -> Result<Vec<String>, String> {
        let _guard = self.gate.lock().map_err(|_| "journal unavailable")?;
        let mut list = Vec::new();
        for file in fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let file = file.map_err(|e| e.to_string())?;
            if let Some(ctx) = file
                .file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".jsonl"))
            {
                if self.read_owned(scope, ctx).is_ok() {
                    list.push(ctx.to_owned());
                }
            }
        }
        list.sort();
        Ok(list)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("A2A_MAX_PINGPONG_TURNS", InputType::Integer, None),
        Input::new("A2A_PROVIDER_ORG", InputType::Text, None),
        Input::new("A2A_PROVIDER_URL", InputType::Text, None),
        Input::new("A2A_RATE_LIMIT", InputType::Integer, None),
    ]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        context_id,
        input_id,
    }
    Part {
        data,
        file,
        mime_type ["mimeType"] || "",
        name || "",
        raw,
        text,
        url,
    }
    Result {
        message,
        task,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Params {
        context_id ["contextId"] || "",
        message || {},
    }
    Rec {
        agent_slug => "",
        created_iso => "",
        owner => "",
        reply => "",
        tenant => "",
    }
}

crate::native::inputs::required! {
    Entry {
        owner,
    }
    Part {
        raw,
    }
    Rec {
        context_id,
        created_at,
        push_url,
        state,
        task_id,
    }
    Result {
        message,
        task,
    }
    Task {
        status,
    }
    V03 {
        file_with_uri ["fileWithUri"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        owner ["owner"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Part {
        filename_or_name ["filename", "name"],
        mediatype_or_mimetype ["mediaType", "mimeType"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Msg {
        context_id ["contextId"] || "",
        message_id ["messageId"] || "",
        parts => [],
    }
    Payload {
        id,
        status,
    }
    Rec {
        push_url,
    }
    V03 {
        file_with_uri ["fileWithUri"],
        mime_type ["mimeType"] || "",
        name || "",
    }
}

crate::native::inputs::edits! {
    Task {
        pop_artifacts remove ["artifacts"] => null,
    }
}

crate::native::inputs::assign! {
    Card {
        set_security ["security"],
        set_security_schemes ["securitySchemes"],
    }
    Msg {
        set_context_id ["contextId"],
    }
    Rec {
        set_push_url ["push_url"],
        set_state ["state"],
    }
    Status {
        set_message ["message"],
    }
    Task {
        set_artifacts ["artifacts"],
    }
}
