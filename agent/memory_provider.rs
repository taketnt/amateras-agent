//! Synchronous, explicitly registered local memory implementations only.
use super::memory_caller_scope::MemoryScope;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Mutex};
pub const PRE_COMPRESS_CHECKPOINT_API_VERSION: u32 = 2;
pub const INDICATOR_GLYPH: &str = "🧠";
pub fn is_core_memory_provider(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "" | "default" | "builtin" | "built-in" | "none"
    )
}
pub fn is_trivial_prompt(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() || text.starts_with('/') {
        return true;
    }
    let words = text.trim_end_matches(|c: char| {
        c.is_whitespace() || "!?.:;,\\\"'~‘’“”—–…()[]{}<>*&^%$#@+=`".contains(c)
    });
    matches!(
        words.to_ascii_lowercase().as_str(),
        "yes"
            | "no"
            | "ok"
            | "okay"
            | "sure"
            | "thanks"
            | "thank you"
            | "y"
            | "n"
            | "yep"
            | "nope"
            | "yeah"
            | "nah"
            | "hi"
            | "hey"
            | "hello"
            | "yo"
            | "sup"
            | "continue"
            | "go ahead"
            | "do it"
            | "proceed"
            | "got it"
            | "cool"
            | "nice"
            | "great"
            | "done"
            | "next"
            | "lgtm"
            | "k"
    )
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecallStatus {
    pub provider_label: String,
    pub count: usize,
    pub glyph: String,
}
impl RecallStatus {
    pub fn new(label: &str, count: usize) -> Self {
        Self {
            provider_label: label.into(),
            count,
            glyph: INDICATOR_GLYPH.into(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryMessage {
    pub role: String,
    pub text: String,
}
pub trait MemoryStore {
    fn recent(&self, limit: usize) -> Result<Vec<MemoryMessage>, String>;
}
pub struct SessionMemory(pub Vec<MemoryMessage>);
impl MemoryStore for SessionMemory {
    fn recent(&self, limit: usize) -> Result<Vec<MemoryMessage>, String> {
        if !(1..=100).contains(&limit) {
            return Err("Invalid memory history limit".into());
        }
        Ok(self.0[self.0.len().saturating_sub(limit)..].to_vec())
    }
}
#[derive(Default)]
pub struct CommittedScopeVersions(Mutex<BTreeMap<String, String>>);
impl CommittedScopeVersions {
    pub fn note(&self, scope: &str, version: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(scope.into(), version.into());
    }
    pub fn pending(&self) -> BTreeMap<String, String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn mark_examined(&self, examined: &BTreeMap<String, String>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|scope, version| examined.get(scope) != Some(&*version));
    }
}
pub trait MemoryProvider: Send {
    fn name(&self) -> &str;
    fn local_only(&self) -> bool {
        false
    }
    fn is_available(&self) -> bool;
    fn unavailable_reason(&self) -> String {
        "Memory provider unavailable".into()
    }
    fn initialize(
        &mut self,
        owner: &MemoryScope,
        session: &str,
        metadata: &Value,
    ) -> Result<(), String>;
    fn bind_store(&mut self, _store: &dyn MemoryStore) -> Result<(), String> {
        Ok(())
    }
    fn system_prompt_block(&self) -> String {
        String::new()
    }
    fn prefetch(&mut self, _query: &str, _session: &str) -> Result<String, String> {
        Ok(String::new())
    }
    fn recall_status(&self) -> Option<RecallStatus> {
        None
    }
    fn sync_turn(
        &mut self,
        _session: &str,
        _user: &str,
        _assistant: &str,
        _messages: &[Value],
    ) -> Result<(), String> {
        Ok(())
    }
    fn get_tool_schemas(&self) -> Vec<Value> {
        vec![]
    }
    fn handle_tool_call(&mut self, _name: &str, _args: &Value) -> Result<Value, String> {
        Err("Unknown memory operation".into())
    }
    fn on_turn_start(&mut self, _turn: u64, _text: &str) {}
    fn identity_signature(&self) -> Value {
        serde_json::json!({})
    }
    fn on_session_end(&mut self, _messages: &[Value]) -> Result<(), String> {
        Ok(())
    }
    fn on_session_switch(
        &mut self,
        _session: &str,
        _parent: &str,
        _reset: bool,
        _rewound: bool,
    ) -> Result<(), String> {
        Ok(())
    }
    fn checkpoint_api_version(&self) -> u32 {
        1
    }
    fn on_pre_compress(&mut self, _messages: &[Value], required: bool) -> Result<String, String> {
        if required {
            Err("Memory checkpoint unavailable".into())
        } else {
            Ok(String::new())
        }
    }
    fn on_memory_write(&mut self, _action: &str, _target: &str, _content: &str, _metadata: &Value) {
    }
    fn on_delegation(&mut self, _task: &str, _result: &str, _child: &str) {}
    fn shutdown(&mut self) {}
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    MemoryMessage {
        role,
        text,
    }
}

crate::native::inputs::required! {
    Metadata {
        previous_content,
        scope_version,
    }
}
