//! Explicit session-scoped local memory. No global provider registry, remote
//! requests, implicit model calls or automatic deletion.
use super::{
    memory_caller_scope::{refused_tool_message, MemoryScope, SessionHistory},
    memory_context::provider_visible_messages,
    memory_cron_retention::CronRunRetention,
    memory_manager_tools::normalize_tool_schema,
    memory_provider::{MemoryProvider, SessionMemory, PRE_COMPRESS_CHECKPOINT_API_VERSION},
};
use crate::persistence::conversation::messages::MessageRepository;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub struct MemoryManager {
    owner: MemoryScope,
    session: String,
    context: String,
    retention: CronRunRetention,
    providers: Vec<Box<dyn MemoryProvider>>,
    tools: BTreeMap<String, (usize, Value)>,
    exposed: BTreeSet<String>,
    scrub: Box<dyn Fn(&str) -> String + Send + Sync>,
    closed: bool,
    ended: bool,
}
fn valid_session(session: &str) -> bool {
    !session.trim().is_empty()
        && session.trim() == session
        && !session.chars().any(char::is_control)
}
fn redact(v: &mut Value, scrub: &dyn Fn(&str) -> String) {
    match v {
        Value::String(s) => *s = scrub(s),
        Value::Array(a) => {
            for item in a {
                redact(item, scrub)
            }
        }
        Value::Object(o) => {
            for (k, v) in o {
                let key = k.to_ascii_lowercase().replace(['_', '-'], "");
                if [
                    "authorization",
                    "password",
                    "secret",
                    "apikey",
                    "privatekey",
                    "accesstoken",
                    "refreshtoken",
                    "cookie",
                ]
                .iter()
                .any(|s| key.contains(*s))
                {
                    *v = json!("***")
                } else {
                    redact(v, scrub)
                }
            }
        }
        _ => {}
    }
}
impl MemoryManager {
    pub fn new(
        owner: MemoryScope,
        session: &str,
        context: &str,
        scrub: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> Result<Self, String> {
        if !valid_session(session) {
            return Err("Invalid memory session".into());
        }
        Ok(Self {
            owner,
            session: session.into(),
            context: context.into(),
            retention: CronRunRetention::new(context),
            providers: vec![],
            tools: BTreeMap::new(),
            exposed: BTreeSet::new(),
            scrub: Box::new(scrub),
            closed: false,
            ended: false,
        })
    }
    fn check(&self, caller: &MemoryScope) -> Result<(), String> {
        self.owner.verify(caller)?;
        if self.closed {
            return Err("Memory manager closed".into());
        }
        Ok(())
    }
    fn visible(&self, rows: &[Value]) -> Vec<Value> {
        let mut rows = provider_visible_messages(rows);
        for row in &mut rows {
            redact(row, &*self.scrub)
        }
        rows
    }
    /// Provider ownership is transferred, never shared between manager instances.
    pub fn add_provider(
        &mut self,
        caller: &MemoryScope,
        mut provider: Box<dyn MemoryProvider>,
        metadata: &Value,
    ) -> Result<(), String> {
        self.check(caller)?;
        let name = provider.name().to_owned();
        if !provider.local_only() || name.trim().is_empty() {
            return Err("Explicit local memory provider required".into());
        }
        if self
            .providers
            .iter()
            .any(|p| p.name() == name || (p.name() != "builtin" && name != "builtin"))
        {
            return Err("Duplicate memory provider".into());
        }
        if !provider.is_available() {
            return Err(provider.unavailable_reason());
        }
        let mut options = json!({"session_id":self.session,"agent_context":self.context,
            "agent_identity":self.owner.agent_identity(),"amateras_home":self.owner.home()});
        for k in [
            "resumed",
            "message_count",
            "platform",
            "parent_session_id",
            "session_title",
            "session_title_source",
            "cwd",
        ] {
            if let Some(v) = metadata.get(k) {
                options[k] = v.clone()
            }
        }
        redact(&mut options, &*self.scrub);
        provider.initialize(&self.owner, &self.session, &options)?;
        let idx = self.providers.len();
        for raw in provider.get_tool_schemas() {
            if let Some(schema) = normalize_tool_schema(&raw) {
                let key = schema["name"].as_str().unwrap_or_default();
                self.tools
                    .entry(key.to_owned())
                    .or_insert_with(|| (idx, schema.clone()));
            }
        }
        self.providers.push(provider);
        Ok(())
    }
    /// Rebuild a bounded snapshot from the verified active profile. No transcript
    /// reader or callback is retained after this call.
    pub fn restore_history<R: MessageRepository>(
        &mut self,
        caller: &MemoryScope,
        limit: usize,
        open: impl FnOnce(&std::path::Path) -> Result<R, String>,
    ) -> Result<usize, String> {
        self.check(caller)?;
        if self.context != "primary" {
            return Ok(0);
        }
        let history = SessionHistory::new(self.owner.clone(), self.session.clone().into());
        let store = SessionMemory(history.read(caller, limit, open, &*self.scrub)?);
        for p in &mut self.providers {
            p.bind_store(&store)?
        }
        Ok(store.0.len())
    }
    pub fn get_all_tool_schemas(
        &self,
        caller: &MemoryScope,
        core: &BTreeSet<String>,
    ) -> Result<Vec<Value>, String> {
        self.check(caller)?;
        Ok(self
            .tools
            .iter()
            .filter(|(k, _)| !core.contains(*k))
            .map(|(_, (_, s))| s.clone())
            .collect())
    }
    pub fn set_exposed_tools(
        &mut self,
        caller: &MemoryScope,
        names: BTreeSet<String>,
    ) -> Result<(), String> {
        self.check(caller)?;
        self.exposed.clear();
        if names.iter().any(|n| !self.tools.contains_key(n)) {
            return Err("Unknown memory tool".into());
        }
        self.exposed = names;
        Ok(())
    }
    pub fn handle_tool_call(
        &mut self,
        caller: &MemoryScope,
        name: &str,
        args: &Value,
        approve: impl FnOnce(&MemoryScope, &str, &str, &Value) -> bool,
    ) -> Result<Value, String> {
        self.check(caller)?;
        if !args.is_object() || !self.exposed.contains(name) {
            return Err(refused_tool_message(name));
        }
        let (idx, _) = self
            .tools
            .get(name)
            .ok_or_else(|| refused_tool_message(name))?;
        let mut args = args.clone();
        redact(&mut args, &*self.scrub);
        if !approve(caller, &self.session, name, &args) {
            return Err(refused_tool_message(name));
        }
        let mut result = self.providers[*idx].handle_tool_call(name, &args)?;
        redact(&mut result, &*self.scrub);
        Ok(result)
    }
    pub fn build_system_prompt(
        &self,
        caller: &MemoryScope,
        enabled: bool,
    ) -> Result<String, String> {
        self.check(caller)?;
        if !enabled {
            return Ok(String::new());
        }
        Ok(self
            .providers
            .iter()
            .map(|p| (self.scrub)(&p.system_prompt_block()))
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"))
    }
    pub fn prefetch_all(&mut self, caller: &MemoryScope, query: &str) -> Result<String, String> {
        self.check(caller)?;
        let query = (self.scrub)(query);
        if self.context == "subagent" || query.trim().is_empty() {
            return Ok(String::new());
        }
        let mut parts = vec![];
        for p in &mut self.providers {
            if let Ok(s) = p.prefetch(&query, &self.session) {
                if !s.trim().is_empty() {
                    parts.push((self.scrub)(&s))
                }
            }
        }
        Ok(parts.join("\n\n"))
    }
    pub fn describe_recall(&self, caller: &MemoryScope) -> Result<String, String> {
        self.check(caller)?;
        Ok(self
            .providers
            .iter()
            .filter_map(|p| p.recall_status())
            .map(|v| {
                let text = match v.count {
                    0 => "recalled relevant memory".into(),
                    1 => "recalled 1 memory".into(),
                    n => format!("recalled {n} memories"),
                };
                format!("{} {} — {text}", v.glyph, v.provider_label)
            })
            .collect::<Vec<_>>()
            .join("  "))
    }
    pub fn on_turn_start(
        &mut self,
        caller: &MemoryScope,
        turn: u64,
        text: &str,
    ) -> Result<(), String> {
        self.check(caller)?;
        if self.context != "subagent" {
            let text = (self.scrub)(text);
            for p in &mut self.providers {
                p.on_turn_start(turn, &text)
            }
        }
        Ok(())
    }
    pub fn sync_all(
        &mut self,
        caller: &MemoryScope,
        user: &str,
        assistant: &str,
        messages: &[Value],
        explainer: impl Fn(&str) -> bool,
    ) -> Result<(), String> {
        self.check(caller)?;
        if self.context == "subagent"
            || !self.retention.admit_turn(&json!(assistant), explainer)
            || user.trim().is_empty()
        {
            return Ok(());
        }
        let rows = self.visible(messages);
        let (user, assistant) = ((self.scrub)(user), (self.scrub)(assistant));
        for p in &mut self.providers {
            p.sync_turn(&self.session, &user, &assistant, &rows)?
        }
        Ok(())
    }
    pub fn on_session_end(
        &mut self,
        caller: &MemoryScope,
        messages: &[Value],
        explainer: impl Fn(&str) -> bool,
    ) -> Result<(), String> {
        self.check(caller)?;
        if self.ended
            || self.context == "subagent"
            || !self.retention.admits_session_end(messages, explainer)
        {
            return Ok(());
        }
        let rows = self.visible(messages);
        self.ended = true;
        for p in &mut self.providers {
            p.on_session_end(&rows)?
        }
        Ok(())
    }
    pub fn on_session_switch(
        &mut self,
        caller: &MemoryScope,
        new_session: &str,
        parent: &str,
        reset: bool,
        rewound: bool,
    ) -> Result<(), String> {
        self.check(caller)?;
        if !valid_session(new_session) {
            return Err("Invalid memory session".into());
        }
        self.exposed.clear();
        for p in &mut self.providers {
            if let Err(err) = p
                .bind_store(&SessionMemory(vec![]))
                .and_then(|_| p.on_session_switch(new_session, parent, reset, rewound))
            {
                self.closed = true;
                return Err(err);
            }
        }
        self.session = new_session.into();
        self.retention = CronRunRetention::new(&self.context);
        self.ended = false;
        Ok(())
    }
    pub fn supports_pre_compress_checkpoint(&self) -> bool {
        !self.closed
            && self
                .providers
                .iter()
                .any(|p| p.checkpoint_api_version() >= PRE_COMPRESS_CHECKPOINT_API_VERSION)
    }
    pub fn on_pre_compress(
        &mut self,
        caller: &MemoryScope,
        messages: &[Value],
        evidence: Option<&[Value]>,
        required: bool,
    ) -> Result<String, String> {
        self.check(caller)?;
        let rows = self.visible(messages);
        let evidence = evidence.map(|r| self.visible(r));
        let mut done = false;
        let mut parts = vec![];
        for p in &mut self.providers {
            let capable = p.checkpoint_api_version() >= PRE_COMPRESS_CHECKPOINT_API_VERSION;
            let source = if capable {
                evidence.as_deref().unwrap_or(&rows)
            } else {
                rows.as_slice()
            };
            match p.on_pre_compress(source, required && capable) {
                Ok(text) => {
                    done |= capable;
                    if !text.trim().is_empty() {
                        parts.push((self.scrub)(&text))
                    }
                }
                Err(e) if required && capable => return Err(e),
                _ => {}
            }
        }
        if required && !done {
            return Err("Memory checkpoint unavailable. Preserve original transcript.".into());
        }
        Ok(parts.join("\n\n"))
    }
    pub fn notify_memory_tool_write(
        &mut self,
        caller: &MemoryScope,
        args: &Value,
        result: &Value,
        version: Option<&str>,
    ) -> Result<(), String> {
        self.check(caller)?;
        if result["success"] != true
            || result["unchanged"] == true
            || !self.retention.admits_followups()
        {
            return Ok(());
        }
        let target = args["target"].as_str().unwrap_or("memory");
        let batch = args["operations"].as_array().filter(|a| !a.is_empty());
        for (i, op) in batch
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(args))
            .iter()
            .enumerate()
        {
            let Some(action @ ("add" | "patch" | "replace" | "remove")) = op["action"].as_str()
            else {
                continue;
            };
            if result["unchanged_operations"]
                .as_array()
                .is_some_and(|a| a.contains(&json!(i + 1)))
            {
                continue;
            }
            let mut metadata = json!({"scope_version":version,"old_text":op["old_text"]});
            let key = match action {
                "patch" => "patched",
                "remove" => "removed",
                _ => "replaced",
            };
            let index = (i + 1).to_string();
            let old = if batch.is_some() {
                &result[format!("{key}_entries")][&index]
            } else if action == "patch" {
                &result["patched_entry_before"]
            } else {
                &result[format!("{key}_entry")]
            };
            if let Some(text) = old.as_str() {
                metadata["previous_content"] = json!(text)
            }
            let after = if batch.is_some() {
                &result["patched_entries_after"][&index]
            } else {
                &result["patched_entry_after"]
            };
            let content = after
                .as_str()
                .or_else(|| op["content"].as_str())
                .or_else(|| op["new_text"].as_str())
                .unwrap_or("");
            redact(&mut metadata, &*self.scrub);
            let content = (self.scrub)(content);
            for p in &mut self.providers {
                p.on_memory_write(action, target, &content, &metadata)
            }
        }
        Ok(())
    }
    pub fn shutdown_all(&mut self, caller: &MemoryScope) -> Result<(), String> {
        self.owner.verify(caller)?;
        self.closed = true;
        self.tools.clear();
        self.exposed.clear();
        for mut p in self.providers.drain(..) {
            p.shutdown()
        }
        Ok(())
    }
}

crate::native::patterns::compiled!(TOKEN_PATTERN, r#"[A-Za-z0-9_\-./+]{16,}"#);

crate::native::inputs::fields! {
    Kwargs {
        agent_context,
        agent_identity,
    }
    Params {
        require_checkpoint,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        patched_entries_after || {},
        patched_entry_after,
        patched_entry_before,
        staged,
        success,
        unchanged,
        unchanged_operations,
    }
}

pub const SYNC_DRAIN_TIMEOUT_S: f64 = 5.0;
pub const REDACTION_WAIT_S: f64 = 30.0;
pub const SCRUB_SLICE_S: f64 = 0.001;
pub const SCRUB_HEAD_START_S: f64 = 0.5;
pub const CATCH_UP_CAP_S: f64 = 2.0;
pub const EXTERNAL_PREFETCH_TIMEOUT_S: f64 = 8.0;
pub const BACKGROUND_CALL_STALL_S: f64 = 30.0;
pub const MAX_STUCK_CALLS: usize = 4;
pub const PROBE_INTERVAL_S: f64 = 60.0;
pub const RECALL_SPILL_CHARS: usize = 10_000;
pub const MAX_INFLIGHT_CALLS: usize = 16;

crate::native::inputs::required! {
    Kwargs {
        previous_message,
    }
    ResultBox {
        error,
    }
    Schema {
        name,
    }
    SpillConfig {
        max_chars,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        previous_message ["previous_message"],
    }
    Params {
        metadata ["metadata"],
    }
    ResultBox {
        error ["error"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Op {
        content_or_new_text ["content", "new_text"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Memory {
        prefetch_spill_enabled => false,
    }
    Op {
        action || "",
        content,
        new_text || "",
        old_text,
    }
    ResultBox {
        value => "",
    }
    ToolArgs {
        operations,
        target || "memory",
    }
}

crate::native::inputs::edits! {
    Metadata {
        pop_previous_content remove ["previous_content"] => null,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_require_checkpoint ["require_checkpoint"],
        set_rewound ["rewound"] => true,
    }
    Metadata {
        set_old_text ["old_text"],
        set_previous_content ["previous_content"],
        set_scope_version ["scope_version"],
    }
    ResultBox {
        set_error ["error"],
        set_value ["value"],
    }
    SpillConfig {
        set_max_chars ["max_chars"],
    }
}

crate::native::inputs::checks! {
    Result {
        staged_is_not_true ["staged"] ne => true,
        success_is_true ["success"] eq => true,
        unchanged_is_true ["unchanged"] eq => true,
    }
}
