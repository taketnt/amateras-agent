use serde_json::Value;
pub const DEFAULT_TIMEOUT_SECONDS: u64 = 60;
pub const MAX_TIMEOUT_SECONDS: u64 = 300;
pub const DEFAULT_REWAKE_TIMEOUT_SECONDS: u64 = 3600;
pub const MAX_REWAKE_TIMEOUT_SECONDS: u64 = 86400;
pub const DEFAULT_MAX_CONSECUTIVE_WAKES: u64 = 20;
pub const REWAKE_EVENTS: &[&str] = &[
    "on_session_start",
    "post_tool_call",
    "post_llm_call",
    "on_session_end",
    "subagent_stop",
];
const VALID: &[&str] = &[
    "pre_tool_call",
    "on_tool_start",
    "post_tool_call",
    "transform_terminal_output",
    "transform_tool_result",
    "transform_llm_output",
    "pre_llm_call",
    "post_llm_call",
    "on_stream_start",
    "on_stream_delta",
    "on_stream_end",
    "on_interim_message",
    "on_steer_drained",
    "pre_verify",
    "pre_api_request",
    "post_api_request",
    "api_request_error",
    "llm_http_response",
    "pre_auxiliary_call",
    "post_auxiliary_call",
    "transform_api_error_classification",
    "on_session_start",
    "on_session_end",
    "on_session_finalize",
    "on_session_reset",
    "on_session_delete",
    "on_session_open",
    "on_skill_lifecycle",
    "subagent_start",
    "subagent_stop",
    "pre_gateway_dispatch",
    "post_gateway_admission",
    "agent_loop_stopped",
    "pre_approval_request",
    "post_approval_response",
    "on_human_input_request",
    "on_human_input_resolved",
    "on_session_prompt",
    "on_session_prompt_settled",
    "on_room_member_activity",
    "pre_transcription",
    "kanban_task_claimed",
    "kanban_task_completed",
    "kanban_task_blocked",
    "on_kanban_worker_spawned",
    "on_kanban_worker_exited",
    "on_kanban_worker_stale_claim",
    "on_kanban_task_updated",
    "on_kanban_dispatch_tick",
    "gateway_platform_event",
    "pre_command",
    "post_compaction",
    "post_curator_run",
    "pre_background_review",
];
const UNSUPPORTED: &[&str] = &[
    "transform_api_error_classification",
    "pre_background_review",
    "llm_http_response",
];
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ShellHookSpec {
    pub event: String,
    pub command: String,
    pub matcher: Option<String>,
    pub timeout: u64,
    pub fail_closed: bool,
    pub async_rewake: bool,
    pub max_consecutive_wakes: u64,
}
impl ShellHookSpec {
    pub fn matches_tool(
        &self,
        tool: Option<&str>,
        fullmatch: impl FnOnce(&str, &str) -> Option<bool>,
    ) -> bool {
        let Some(pattern) = self.matcher.as_deref() else {
            return true;
        };
        let Some(tool) = tool else {
            return false;
        };
        fullmatch(pattern, tool).unwrap_or(pattern == tool)
    }
    pub fn valid(&self) -> bool {
        let name = self.event.as_str();
        VALID.contains(&name)
            && !UNSUPPORTED.contains(&name)
            && !self.command.trim().is_empty()
            && self.command.len() <= 16384
            && !self.command.chars().any(char::is_control)
            && self.timeout > 0
            && self.timeout
                <= if self.async_rewake {
                    MAX_REWAKE_TIMEOUT_SECONDS
                } else {
                    MAX_TIMEOUT_SECONDS
                }
            && (!self.async_rewake || REWAKE_EVENTS.contains(&name))
            && (!self.fail_closed || name == "pre_tool_call")
            && self.matcher.as_ref().is_none_or(|p| {
                p.len() <= 1024
                    && matches!(name, "pre_tool_call" | "on_tool_start" | "post_tool_call")
            })
    }
}
#[derive(Default)]
pub struct ParsedHooks {
    pub specs: Vec<ShellHookSpec>,
    pub complete: bool,
    pub refused: usize,
}
fn flag(raw: &Value, name: &str, alt: &str) -> Option<bool> {
    raw.get(name)
        .or_else(|| raw.get(alt))
        .map_or(Some(false), Value::as_bool)
}
fn parse_single_entry(event: &str, v: &Value) -> Option<ShellHookSpec> {
    let command = v["command"].as_str()?.trim().into();
    let matcher = if matches!(event, "pre_tool_call" | "on_tool_start" | "post_tool_call")
        && !v["matcher"].is_null()
    {
        let s = v["matcher"].as_str()?.trim();
        (!s.is_empty()).then(|| s.into())
    } else {
        None
    };
    let async_rewake = flag(v, "async_rewake", "asyncRewake")?;
    let (fallback, cap) = if async_rewake {
        (DEFAULT_REWAKE_TIMEOUT_SECONDS, MAX_REWAKE_TIMEOUT_SECONDS)
    } else {
        (DEFAULT_TIMEOUT_SECONDS, MAX_TIMEOUT_SECONDS)
    };
    let timeout = v["timeout"]
        .as_u64()
        .or_else(|| v["timeout"].as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(fallback)
        .min(cap);
    let fail_closed = event == "pre_tool_call" && flag(v, "fail_closed", "failClosed")?;
    let max_consecutive_wakes = v["max_consecutive_wakes"]
        .as_u64()
        .unwrap_or(DEFAULT_MAX_CONSECUTIVE_WAKES);
    let spec = ShellHookSpec {
        event: event.into(),
        command,
        matcher,
        timeout,
        fail_closed,
        async_rewake,
        max_consecutive_wakes,
    };
    spec.valid().then_some(spec)
}
pub fn parse_hooks(block: &Value) -> ParsedHooks {
    let mut result = ParsedHooks {
        complete: true,
        ..Default::default()
    };
    if block.is_null() {
        return result;
    }
    let Some(obj) = block.as_object() else {
        return ParsedHooks::default();
    };
    for (event, entries) in obj {
        let event = event.as_str();
        if matches!(event, "output_spill" | "outbound") {
            continue;
        }
        if UNSUPPORTED.contains(&event) {
            result.refused += 1;
            continue;
        }
        if !VALID.contains(&event) {
            result.complete = false;
            continue;
        }
        if entries.is_null() {
            continue;
        }
        let Some(list) = entries.as_array() else {
            result.complete = false;
            continue;
        };
        for v in list {
            if flag(v, "async_rewake", "asyncRewake") == Some(true)
                && !REWAKE_EVENTS.contains(&event)
            {
                result.refused += 1;
                continue;
            }
            if let Some(spec) = parse_single_entry(event, v) {
                result.specs.push(spec);
            } else {
                result.complete = false;
            }
        }
    }
    result
}
pub fn iter_configured_hooks(cfg: &Value) -> Vec<ShellHookSpec> {
    parse_hooks(&cfg["hooks"]).specs
}
crate::hermes_cli::config::readers! {
    Cfg {
        hooks,
    }
}

crate::native::records::labels! {
    pub enum EntryRefused {
        Refused => "refused",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        async_rewake ["asyncRewake"] => false,
        command,
        fail_closed ["failClosed"] => false,
        matcher,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        hooks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn caps_and_refusal() {
        let parsed = parse_hooks(
            &json!({"pre_tool_call":[{"command":" a ","failClosed":true,"timeout":350},{"command":"b","asyncRewake":true}],"bad":[]}),
        );
        assert!(!parsed.complete);
        assert_eq!(parsed.refused, 1);
        assert_eq!(parsed.specs[0].timeout, 300);
        assert!(parsed.specs[0].fail_closed);
    }
}
