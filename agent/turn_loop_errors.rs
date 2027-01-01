use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Default)]
pub struct OuterErrorVerdict {
    pub action: &'static str,
    pub outer_error_count: usize,
    pub turn_exit_reason: String,
    pub failed: bool,
    pub final_response: Option<String>,
}
pub struct LoopError<'a> {
    pub safe_detail: &'a str,
    pub modules: &'a [&'a str],
    pub shutdown: bool,
    pub api_call_count: usize,
    pub max_iterations: usize,
}
pub trait ErrorHost {
    fn diagnostic(&mut self, text: &str);
    fn persist(&mut self, messages: &[Value]);
    fn site_copy(&self, site: &str, detail: &str) -> String;
    fn append(&mut self, messages: &mut Vec<Value>, message: Value) {
        messages.push(message);
    }
}
pub fn handle_outer_loop_error(
    host: &mut impl ErrorHost,
    error: LoopError<'_>,
    messages: &mut Vec<Value>,
    mut verdict: OuterErrorVerdict,
) -> OuterErrorVerdict {
    verdict.outer_error_count = verdict.outer_error_count.saturating_add(1);
    verdict.action = "break";
    if error.shutdown {
        host.diagnostic("Runtime is shutting down. Saving session.");
        host.persist(messages);
        verdict.failed = true;
        verdict.turn_exit_reason = "interpreter_shutdown".into();
        verdict.final_response = Some(host.site_copy("interpreter_shutdown", ""));
        return verdict;
    }
    let local = error.modules.iter().any(|v| {
        matches!(
            *v,
            "agent.agent_runtime_helpers" | "agent.message_sanitization" | "session_rules.turns"
        )
    }) && !error.modules.contains(&"agent.chat_completion_helpers");
    let context = if local {
        "local message processing after API call"
    } else {
        "API call"
    };
    let detail = error.safe_detail;
    let summary = format!("Error during {context} #{}: {detail}", error.api_call_count);
    host.diagnostic(&summary);
    if let Some(idx) = messages.iter().rposition(|m| m["role"] != "tool") {
        if messages[idx]["role"] == "assistant" {
            let mut done: HashSet<String> = messages[idx + 1..]
                .iter()
                .filter_map(|m| m["tool_call_id"].as_str().map(str::to_owned))
                .collect();
            let calls = messages[idx]["tool_calls"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for c in calls {
                let Some(id) = c["id"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                if !done.insert(id.to_owned()) {
                    continue;
                }
                let name = c["function"]["name"]
                    .as_str()
                    .or_else(|| c["name"].as_str())
                    .unwrap_or("unknown");
                host.append(
                    messages,
                    json!({"role":"tool","name":name,"tool_call_id":id,
                    "content":format!("Error executing tool: {summary}")}),
                );
            }
        }
    }
    let cap = error.max_iterations.clamp(1, 8);
    let reason = if local {
        "local_processing_error"
    } else if verdict.outer_error_count >= cap {
        verdict.failed = true;
        "repeated_outer_errors"
    } else if error.api_call_count >= error.max_iterations.saturating_sub(1) {
        "error_near_max_iterations"
    } else {
        verdict.action = "fallthrough";
        return verdict;
    };
    verdict.turn_exit_reason =
        format!("{reason}({})", summary.chars().take(80).collect::<String>());
    verdict.final_response =
        Some(host.site_copy(if local { reason } else { "loop_error" }, detail));
    verdict
}

crate::native::inputs::fields! {
    Msg {
        role,
        tool_calls,
    }
}

pub const MAX_OUTER_LOOP_ERRORS: usize = 8;

crate::native::inputs::required! {
    Msg {
        tool_calls,
    }
    Tc {
        id,
    }
}

crate::native::inputs::checks! {
    Msg {
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_tool ["role"] eq => "tool",
    }
}
