//! Generation-bound JSON-RPC framing for an explicitly supplied local transport.
//! Does not launch processes, open connections or import environment variables.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};
pub const MIN_CODEX_VERSION: (u32, u32, u32) = (0, 125, 0);
pub fn parse_codex_version(text: &str) -> Option<(u32, u32, u32)> {
    for token in text.split(|c: char| !c.is_ascii_digit() && c != '.') {
        let mut numbers = token.trim_matches('.').split('.');
        if let (Some(Ok(a)), Some(Ok(b)), Some(Ok(c))) = (
            numbers.next().map(str::parse),
            numbers.next().map(str::parse),
            numbers.next().map(str::parse),
        ) {
            return Some((a, b, c));
        }
    }
    None
}
pub fn check_codex_binary(version_output: &str) -> bool {
    parse_codex_version(version_output).is_some_and(|v| v >= MIN_CODEX_VERSION)
}
#[derive(Debug, Clone)]
pub struct CodexAppServerError {
    pub code: i64,
    pub message: String,
    pub post_dispatch: bool,
}
impl std::fmt::Display for CodexAppServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Codex app-server {}: {}", self.code, self.message)
    }
}
impl std::error::Error for CodexAppServerError {}
type Reply = Result<Value, CodexAppServerError>;
fn lost(reason: &str) -> CodexAppServerError {
    CodexAppServerError {
        code: -32000,
        message: reason.into(),
        post_dispatch: true,
    }
}
pub struct CodexAppServerClient {
    generation: u64,
    next: u64,
    pending: BTreeMap<u64, Instant>,
    results: BTreeMap<u64, Reply>,
    notifications: VecDeque<Value>,
    requests: VecDeque<Value>,
    closed: bool,
    initialized: bool,
    initializing: Option<u64>,
}
impl CodexAppServerClient {
    pub fn new(generation: u64) -> Result<Self, String> {
        if generation == 0 {
            return Err("Missing transport generation".into());
        }
        Ok(Self {
            generation,
            next: 1,
            pending: BTreeMap::new(),
            results: BTreeMap::new(),
            notifications: VecDeque::new(),
            requests: VecDeque::new(),
            closed: false,
            initialized: false,
            initializing: None,
        })
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn is_alive(&self) -> bool {
        !self.closed
    }
    pub fn initialized(&self) -> bool {
        self.initialized && !self.closed
    }
    pub fn initialize(&mut self) -> Result<Value, String> {
        if self.initializing.is_some() || self.initialized {
            return Err("Already initialized".into());
        }
        let req=self.request("initialize",json!({"clientInfo":{"name":"amateras","title":"Amateras Agent","version":env!("CARGO_PKG_VERSION")},"capabilities":{}}),Duration::from_secs(10))?;
        self.initializing = req["id"].as_u64();
        Ok(req)
    }
    pub fn initialized_notification(&self) -> Result<Value, String> {
        if !self.initialized() {
            return Err("Initialization not confirmed".into());
        }
        Ok(json!({"method":"initialized"}))
    }
    pub fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        if self.closed
            || !params.is_object()
            || timeout.is_zero()
            || self.pending.len() + self.results.len() >= 1024
        {
            return Err("Transport unavailable".into());
        }
        if method == "initialize" {
            if self.initializing.is_some() || self.initialized {
                return Err("Already initialized".into());
            }
        } else if !self.initialized
            || !matches!(
                method,
                "thread/start"
                    | "thread/resume"
                    | "thread/compact/start"
                    | "turn/start"
                    | "turn/steer"
                    | "turn/interrupt"
            )
        {
            return Err("Unsupported or uninitialized operation".into());
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or("Invalid timeout")?;
        let id = self.next;
        self.next = id.checked_add(1).ok_or("Request id exhausted")?;
        self.pending.insert(id, deadline);
        if method == "initialize" {
            self.initializing = Some(id)
        }
        Ok(json!({"id":id,"method":method,"params":params}))
    }
    pub fn expire(&mut self, now: Instant) {
        self.pending.retain(|id, until| {
            if *until > now {
                return true;
            }
            self.results
                .insert(*id, Err(lost("Request timed out. Outcome unconfirmed.")));
            false
        });
    }
    pub fn dispatch(&mut self, generation: u64, message: Value) -> Result<(), String> {
        if self.closed || generation != self.generation {
            return Err("Stale transport".into());
        }
        self.expire(Instant::now());
        if message.get("result").is_some() || message.get("error").is_some() {
            let id = message["id"].as_u64().ok_or("Missing reply id")?;
            if self.pending.remove(&id).is_none() {
                return Err("Unknown or expired reply".into());
            }
            let result = if let Some(error) = message.get("error") {
                Err(CodexAppServerError {
                    code: error["code"].as_i64().unwrap_or(-1),
                    message: "Local app-server request failed".into(),
                    post_dispatch: true,
                })
            } else {
                Ok(message["result"].clone())
            };
            if self.initializing == Some(id) {
                self.initialized = result.as_ref().is_ok_and(|v| v.is_object());
            }
            self.results.insert(id, result);
        } else if message["method"].is_string() {
            if self.notifications.len() + self.requests.len() >= 4096 {
                self.close();
                return Err("Event buffer full".into());
            }
            if message.get("id").is_some() {
                self.requests.push_back(message)
            } else {
                self.notifications.push_back(message)
            }
        } else {
            return Err("Invalid JSON-RPC message".into());
        }
        Ok(())
    }
    pub fn take_reply(&mut self, id: u64) -> Option<Reply> {
        self.expire(Instant::now());
        self.results.remove(&id)
    }
    pub fn take_server_request(&mut self) -> Option<Value> {
        self.requests.pop_front()
    }
    pub fn take_notification(&mut self) -> Option<Value> {
        self.notifications.pop_front()
    }
    pub fn respond(id: &Value, result: &Value) -> Value {
        json!({"id":id,"result":result})
    }
    pub fn respond_error(id: &Value, code: i64, message: &str) -> Value {
        json!({"id":id,"error":{"code":code,"message":message}})
    }
    pub fn close(&mut self) {
        self.closed = true;
        for id in std::mem::take(&mut self.pending).into_keys() {
            self.results
                .insert(id, Err(lost("Transport closed. Outcome unconfirmed.")));
        }
        self.notifications.clear();
        self.requests.clear();
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None)]
};

crate::native::inputs::fields! {
    Msg {
        result => {},
        transport_lost ["transportLost"],
    }
}

crate::native::inputs::required! {
    Msg {
        error,
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        error ["error"],
        id ["id"],
        method ["method"],
        result ["result"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Err {
        data,
        message => "",
    }
}

crate::native::inputs::edits! {
    SpawnEnv {
        setdefault_rust_log insert ["RUST_LOG"] => "warn",
    }
}

crate::native::inputs::assign! {
    Err {
        set_data ["data"],
    }
    SpawnEnv {
        set_codex_home ["CODEX_HOME"],
    }
}

crate::native::inputs::checks! {
    Msg {
        has_transport_lost ["transportLost"] truthy,
    }
}
