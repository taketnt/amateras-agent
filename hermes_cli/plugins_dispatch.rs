//! Per-profile ordered dispatch. The host enforces callback deadlines and admission.
use crate::tools::mcp::transport::sensitive_arguments;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};

pub const STREAM_HOLDING_HOOK: &str = "transform_llm_output";
pub const EVENT_EMIT_DEPTH_CAP: u8 = 8;
pub const EVENT_PENDING_CAP: usize = 64;
pub const PLUGIN_SECTIONS_START: &str = "<!-- amateras-plugin-sections:start -->";
pub const PLUGIN_SECTIONS_END: &str = "<!-- amateras-plugin-sections:end -->";

pub fn is_valid_system_prompt_section_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

pub fn format_system_prompt_sections(sections: &[(String, String)]) -> String {
    if sections.is_empty() {
        return String::new();
    }
    let blocks = sections
        .iter()
        .map(|(id, text)| {
            format!(
                "## Plugin Context: {id}\n<!-- amateras-plugin-section-chars:{} -->\n\n{text}",
                text.chars().count()
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("{PLUGIN_SECTIONS_START}\n{blocks}\n{PLUGIN_SECTIONS_END}")
}

pub fn system_prompt_sections_limit(config: &Value, context_limit: usize) -> usize {
    config["plugins"]["system_prompt_sections_max_chars"]
        .as_u64()
        .and_then(|i| usize::try_from(i).ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| context_limit.max(8000))
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Owner {
    pub plugin: String,
    pub generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Hook,
    Observer,
    Middleware,
    Event,
    Held,
}

#[derive(Clone)]
pub struct Binding {
    pub owner: Owner,
    pub kind: Kind,
    pub name: String,
    pub callback: u64,
}

pub enum CallbackError {
    Timeout,
    Denied,
    Failed,
}

pub trait Callbacks {
    /// Enforce profile and generation, plugin admission, and exact operation approval.
    fn allowed(&self, binding: &Binding, payload: &Value) -> bool;
    fn invoke(
        &mut self,
        binding: &Binding,
        payload: &Value,
        timeout_seconds: u64,
        depth: u8,
    ) -> Result<Value, CallbackError>;
}

struct Queued {
    ids: Vec<u64>,
    payload: Value,
    depth: u8,
}

#[derive(Default)]
pub struct Dispatch {
    bindings: BTreeMap<u64, Binding>,
    sequence: u64,
    queued: VecDeque<Queued>,
    suppressed_until: BTreeMap<u64, u64>,
    sections: Vec<(Owner, String, String, Option<usize>)>,
}

impl Dispatch {
    pub(super) fn register(&mut self, binding: Binding) -> Result<u64, &'static str> {
        if binding.name.is_empty()
            || binding.name.contains(char::is_control)
            || (binding.kind == Kind::Held && binding.name != STREAM_HOLDING_HOOK)
        {
            return Err("invalid registration");
        }
        self.sequence = self.sequence.checked_add(1).ok_or("registration limit")?;
        self.bindings.insert(self.sequence, binding);
        Ok(self.sequence)
    }

    pub(super) fn unload(&mut self, owner: &Owner) {
        self.bindings.retain(|_, b| &b.owner != owner);
        self.suppressed_until
            .retain(|id, _| self.bindings.contains_key(id));
        self.sections.retain(|(o, _, _, _)| o != owner);
    }

    pub(super) fn enqueue(&mut self, event: &str, payload: Value, depth: u8) -> usize {
        if depth >= EVENT_EMIT_DEPTH_CAP
            || self.queued.len() >= EVENT_PENDING_CAP
            || !payload.is_object()
            || sensitive_arguments(&payload)
        {
            return 0;
        }
        let ids: Vec<u64> = self
            .bindings
            .iter()
            .filter(|(_, b)| b.kind == Kind::Event && b.name == event)
            .map(|(&id, _)| id)
            .collect();
        let count = ids.len();
        if count > 0 {
            self.queued.push_back(Queued {
                ids,
                payload,
                depth: depth + 1,
            });
        }
        count
    }

    pub fn deliver_next(&mut self, host: &mut impl Callbacks) -> Option<usize> {
        let event = self.queued.pop_front()?;
        let mut count = 0;
        for id in event.ids {
            if let Some(b) = self.bindings.get(&id) {
                if host.allowed(b, &event.payload)
                    && host.invoke(b, &event.payload, 30, event.depth).is_ok()
                {
                    count += 1;
                }
            }
        }
        Some(count)
    }

    pub fn holds_stream(&self) -> bool {
        self.bindings.values().any(|b| b.kind == Kind::Held)
    }

    /// A timed out policy callback blocks the tool. Failed holding transforms
    /// withhold the entire reply. No previously produced partial text escapes.
    pub fn invoke_hook(
        &mut self,
        host: &mut impl Callbacks,
        name: &str,
        payload: &Value,
        now_seconds: u64,
        timeout_seconds: u64,
        held: bool,
    ) -> Result<Vec<Value>, &'static str> {
        if sensitive_arguments(payload) {
            return Err("sensitive hook arguments");
        }
        let mut out = Vec::new();
        let mut input = payload.clone();
        for (&id, b) in &self.bindings {
            if b.name != name
                || (held && b.kind != Kind::Held)
                || (!held && !matches!(b.kind, Kind::Hook | Kind::Observer))
            {
                continue;
            }
            let result = if self
                .suppressed_until
                .get(&id)
                .is_some_and(|&v| v > now_seconds)
                || !host.allowed(b, &input)
            {
                Err(CallbackError::Denied)
            } else {
                host.invoke(b, &input, timeout_seconds.clamp(1, 600), 0)
            };
            match result {
                Ok(v) if !sensitive_arguments(&v) => {
                    if b.kind == Kind::Observer || v.is_null() {
                        continue;
                    }
                    if held {
                        let s = v.as_str().ok_or("invalid held transform")?;
                        if s.is_empty() {
                            continue;
                        }
                        if !input.is_object() {
                            return Err("expected transform envelope");
                        }
                        input["text"] = json!(s);
                        out.clear();
                    }
                    out.push(v);
                }
                error => {
                    if matches!(error, Err(CallbackError::Timeout)) {
                        self.suppressed_until
                            .insert(id, now_seconds.saturating_add(60));
                    }
                    if held {
                        return Err("held output unavailable");
                    }
                    if name == "pre_tool_call" && b.kind != Kind::Observer {
                        return Ok(vec![
                            json!({"action":"block","message":"pre_tool_call plugin unavailable"}),
                        ]);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn invoke_middleware(
        &self,
        host: &mut impl Callbacks,
        kind: &str,
        payload: &Value,
        key: &str,
    ) -> Result<Vec<Value>, &'static str> {
        if !payload.is_object() || sensitive_arguments(payload) {
            return Err("invalid middleware payload");
        }
        let mut input = payload.clone();
        let mut out = vec![];
        for b in self
            .bindings
            .values()
            .filter(|b| b.kind == Kind::Middleware && b.name == kind)
        {
            if !host.allowed(b, &input) {
                return Err("middleware denied");
            }
            let reply = host
                .invoke(b, &input, 30, 0)
                .map_err(|_| "middleware failed")?;
            if sensitive_arguments(&reply) || reply["action"] == "block" {
                return Err("request blocked");
            }
            if reply[key].is_object() {
                input[key] = reply[key].clone();
            }
            if !reply.is_null() {
                out.push(reply);
            }
        }
        Ok(out)
    }

    pub(super) fn section(
        &mut self,
        owner: Owner,
        id: &str,
        text: &str,
        cap: Option<usize>,
    ) -> Result<(), &'static str> {
        if !is_valid_system_prompt_section_id(id)
            || cap == Some(0)
            || self.sections.iter().any(|s| s.1 == id)
        {
            return Err("invalid or duplicate section");
        }
        self.sections.push((owner, id.into(), text.into(), cap));
        Ok(())
    }

    pub fn render_system_prompt_sections(
        &self,
        limit: usize,
        active: impl Fn(&Owner) -> bool,
    ) -> String {
        let mut left = limit;
        let mut blocks = Vec::new();
        for (owner, id, text, cap) in &self.sections {
            if !active(owner) || text.trim().is_empty() {
                continue;
            }
            let n = text.chars().count();
            let text = if n > left.min(cap.unwrap_or(limit)) {
                format!("[Section omitted: {n} characters exceed the configured limit.]")
            } else {
                text.clone()
            };
            if let Some(rest) = left.checked_sub(text.chars().count()) {
                left = rest;
                blocks.push((id.clone(), text));
            }
        }
        format_system_prompt_sections(&blocks)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct RenderedPluginSystemPromptSection {
        id: String,
        content: String,
        position: String,
        plugin: String,
    }
}

pub fn matches_hook_timeout_bounded_hooks(value: &str) -> bool {
    matches!(
        value,
        "on_tool_start"
            | "post_tool_call"
            | "transform_terminal_output"
            | "transform_tool_result"
            | "transform_llm_output"
            | "pre_llm_call"
            | "post_llm_call"
            | "pre_api_request"
            | "post_api_request"
            | "api_request_error"
            | "pre_auxiliary_call"
            | "post_auxiliary_call"
            | "pre_verify"
            | "pre_background_review"
            | "on_session_start"
            | "on_session_end"
            | "on_session_open"
            | "on_steer_drained"
            | "post_gateway_admission"
            | "pre_command"
            | "post_compaction"
    )
}

pub fn matches_hook_caller_thread_hooks(value: &str) -> bool {
    matches!(value, "subagent_stop" | "llm_http_response")
}

crate::native::patterns::compiled!(
    SYSTEM_PROMPT_SECTION_ID_PATTERN,
    r#"\A(?:^[a-z0-9][a-z0-9._-]{0,127}$)\z"#
);

crate::native::inputs::fields! {
    Kwargs {
        session_id,
        tool_call_id,
    }
}

pub const HOOK_TIMEOUT_SUPPRESSION_SECONDS: f64 = 60.0;
pub const HOOK_MAX_ABANDONED_WORKERS: usize = 3;
pub const MIN_SYSTEM_PROMPT_SECTIONS_CHARS: usize = 8_000;
pub const SECTION_STUB_CHARS: usize = 500;
pub const HOOK_CALLBACK_TIMEOUT_SECS: f64 = 30.0;
pub const MAX_HOOK_CALLBACK_TIMEOUT_SECS: f64 = 600.0;
pub const PLUGIN_COMMAND_AWAIT_TIMEOUT_SECS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Outcome {
        value,
    }
}

crate::native::inputs::required! {
    Failure {
        exc,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Failure {
        exc ["exc"],
    }
    Kwargs {
        tool_call_id ["tool_call_id"],
        tool_name ["tool_name"],
    }
}

crate::native::inputs::assign! {
    Failure {
        set_exc ["exc"],
    }
    Outcome {
        set_value ["value"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host;
    impl Callbacks for Host {
        fn allowed(&self, _: &Binding, _: &Value) -> bool {
            true
        }
        fn invoke(
            &mut self,
            _: &Binding,
            _: &Value,
            _: u64,
            _: u8,
        ) -> Result<Value, CallbackError> {
            Err(CallbackError::Timeout)
        }
    }

    #[test]
    fn unloading_invalidates_pending_callbacks_and_guards_fail_closed() {
        let mut bus = Dispatch::default();
        let owner = Owner {
            plugin: "a".into(),
            generation: 2,
        };
        for (kind, name) in [(Kind::Event, "a:done"), (Kind::Hook, "pre_tool_call")] {
            bus.register(Binding {
                owner: owner.clone(),
                kind,
                name: name.into(),
                callback: 1,
            })
            .unwrap();
        }
        assert_eq!(bus.enqueue("a:done", json!({}), 8), 0);
        assert_eq!(bus.enqueue("a:done", json!({}), 0), 1);
        let out = bus
            .invoke_hook(&mut Host, "pre_tool_call", &json!({}), 1, 30, false)
            .unwrap();
        assert_eq!(out[0]["action"], "block");
        bus.unload(&owner);
        assert_eq!(bus.deliver_next(&mut Host), Some(0));
    }
}
