//! Explicit, profile-scoped SDK services. No process-global discovery or secret forwarding.
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    tools::registry::{Selection, ToolRegistry},
};
use rusqlite::Connection;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const CURATED_MEMORY_DELIMITER: &str = "\n§\n";
pub fn configure_sqlite(db: &Connection) -> rusqlite::Result<String> {
    db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
        .or_else(|_| db.query_row("PRAGMA journal_mode", [], |r| r.get(0)))
}
pub fn is_default_soul(text: &str, templates: &[&str]) -> bool {
    let normalize = |s: &str| s.replace("\r\n", "\n").trim().to_owned();
    let input = normalize(text);
    templates.iter().any(|s| normalize(s) == input)
}
pub type ServiceResult<T = Value> = Result<T, &'static str>;
#[derive(Clone, Debug, Default)]
pub struct Profiles {
    pub names: Vec<String>,
    pub active: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessRole {
    Gateway,
    Tui,
    Cli,
    Worker,
    Serve,
}
#[derive(Clone, Debug, Default)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub category: Option<String>,
    pub enabled: bool,
    pub path: PathBuf,
}
#[derive(Clone, Debug, Default)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub description: String,
}
#[derive(Clone, Debug, Default)]
pub struct SessionOrigin {
    pub platform: String,
    pub chat_id: String,
    pub chat_type: String,
    pub thread_id: String,
    pub user_id: String,
    pub user_name: String,
}
#[derive(Clone, Debug, Default)]
pub struct ClientInfo {
    pub name: Option<String>,
    pub version: Option<String>,
    pub kind: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct ClientPresence {
    pub name: Option<String>,
    pub kind: Option<String>,
    pub idle_seconds: Option<f64>,
    pub basis: Option<String>,
    pub can_alert: Option<bool>,
    pub connection_id: String,
}
pub trait SessionService {
    fn ask(&self, title: &str, choices: &[Choice]) -> Option<String>;
    fn session_id(&self) -> &str {
        ""
    }
    fn key(&self) -> &str {
        ""
    }
    fn cwd(&self) -> Option<&Path> {
        None
    }
    fn origin(&self) -> Option<SessionOrigin> {
        None
    }
    fn viewers(&self) -> Vec<ClientPresence> {
        Vec::new()
    }
    fn post(&self, _text: &str) -> ServiceResult {
        Err("posting unavailable")
    }
    fn inject(&self, _text: &str) -> bool {
        false
    }
}
pub trait StateService {
    fn get(&self, key: &str, default: &Value) -> ServiceResult;
    fn set(&mut self, key: &str, value: &Value) -> ServiceResult<()>;
    fn delete(&mut self, key: &str) -> ServiceResult<()>;
}
pub trait EventService {
    fn emit(&mut self, event: &str, payload: &Value) -> ServiceResult<bool>;
}
pub trait ToolsService {
    fn call(&mut self, name: &str, args: &Value) -> ServiceResult;
}
pub struct ScopedTools<'a> {
    pub registry: &'a ToolRegistry,
    pub selection: &'a Selection,
    pub context: &'a ApprovalContext,
    pub gate: &'a mut ScopedGate,
}
impl ToolsService for ScopedTools<'_> {
    fn call(&mut self, name: &str, args: &Value) -> ServiceResult {
        let data = self.registry.dispatch(
            self.context,
            Some(&mut *self.gate),
            self.selection,
            name,
            args,
        );
        Ok(serde_json::from_str(&data).unwrap_or(Value::String(data)))
    }
}
#[derive(Clone, Debug, Default)]
pub struct McpResult {
    pub ok: bool,
    pub result: Value,
    pub error: Option<String>,
    pub structured: Value,
    pub truncated: bool,
}
pub trait McpService {
    fn call(
        &mut self,
        server: &str,
        tool: &str,
        args: &Value,
        timeout: f64,
    ) -> ServiceResult<McpResult>;
}
pub trait SettingsService {
    fn get(&self, key: &str, default: &Value) -> ServiceResult;
    fn set(&mut self, key: &str, value: &Value) -> ServiceResult<()>;
}
pub struct Services<'a> {
    pub session: &'a dyn SessionService,
    pub settings: &'a mut dyn SettingsService,
    pub state: &'a mut dyn StateService,
    pub events: &'a mut dyn EventService,
    pub tools: &'a mut dyn ToolsService,
    pub mcp: Option<&'a mut dyn McpService>,
    pub profiles: &'a Profiles,
    pub role: ProcessRole,
    pub skills: &'a [SkillInfo],
    pub directory: &'a Path,
    pub redact: &'a dyn Fn(&str) -> String,
}
