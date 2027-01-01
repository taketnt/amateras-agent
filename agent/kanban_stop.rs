use serde_json::Value;
pub fn session_called_kanban_terminal(messages: &[Value]) -> bool {
    fn terminal(name: Option<&str>) -> bool {
        matches!(
            name,
            Some(
                "kanban_complete"
                    | "kanban_schedule"
                    | "kanban_block"
                    | "kanban_request_review"
                    | "kanban_request_changes"
            )
        )
    }
    messages.iter().any(|m| match m["role"].as_str() {
        Some("tool") => terminal(m["name"].as_str()),
        Some("assistant") => m["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|call| {
                terminal(
                    call["function"]["name"]
                        .as_str()
                        .or_else(|| call["name"].as_str()),
                )
            }),
        _ => false,
    })
}
pub fn build_kanban_stop_nudge(
    owned_task: Option<&str>,
    setting: &str,
    messages: &[Value],
    attempts: usize,
    max_attempts: usize,
) -> Option<String> {
    let id = owned_task?.trim();
    if id.is_empty()
        || matches!(
            setting.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "no" | "off"
        )
        || attempts >= max_attempts
        || session_called_kanban_terminal(messages)
    {
        return None;
    }
    Some(format!("Task {id} still requires a board handoff. Complete it with kanban_complete, request review with kanban_request_review, or report a blocker with kanban_block. For a review use kanban_complete or kanban_request_changes."))
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_STOP_NUDGE", InputType::Flag, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
    ]
};

crate::native::inputs::fields! {
    Msg {
        name || "",
        role,
        tool_calls || [],
    }
}

pub const DEFAULT_MAX_ATTEMPTS: usize = 2;

crate::native::inputs::fields! {
    @module option_inputs;
    Fn {
        name,
    }
    Tc {
        function,
        name,
    }
}
