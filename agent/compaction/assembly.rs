use serde_json::Value;

pub fn fresh_compaction_message_copy(message: &Value) -> Value {
    let mut row = message.clone();
    if let Some(m) = row.as_object_mut() {
        m.remove("_db_persisted");
    }
    row
}

pub fn template_visible_role(message: &Value) -> Option<&str> {
    let role = message["role"].as_str()?;
    let calls = &message["tool_calls"];
    let tool_call = match calls {
        Value::Array(items) => !items.is_empty(),
        Value::Object(obj) => !obj.is_empty(),
        Value::String(s) => !s.is_empty(),
        Value::Bool(v) => *v,
        Value::Null => false,
        Value::Number(n) => n.as_f64() != Some(0.),
    };
    if role == "tool" || role == "assistant" && tool_call {
        None
    } else {
        Some(role)
    }
}

pub fn last_template_visible_role(rows: &[Value]) -> Option<&str> {
    rows.iter().rev().find_map(template_visible_role)
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct TurnRequests {
        ask: std::collections::BTreeMap<String, serde_json::Value>,
        units: Vec<String>,
        sources: Vec<std::collections::BTreeMap<String, serde_json::Value>>,
    }
}

pub const ORDERED_DANGEROUS_CONFIRMATION_PATTERNS: &[&str] = &[
    "confirm forced restart",
    "confirm forced reboot",
    "confirm shutdown",
    "confirm reboot",
    "confirm power off",
    "yes, delete everything",
    "confirm wipe",
    "confirm factory reset",
    "確認強制重開機",
    "確認強制重開",
    "確認重啟",
];

pub fn matches_non_final_finish_reasons(value: &str) -> bool {
    matches!(
        value,
        "incomplete"
            | "length"
            | "tool_calls"
            | "verification_required"
            | "verify_hook_continue"
            | "background_completion_pending"
            | "kanban_terminal_required"
    )
}

pub const ORDERED_INTERIM_ASSISTANT_FLAGS: &[&str] = &[
    "_length_continuation_fragment",
    "_dropped_toolcall_nudge",
    "_kanban_stop_synthetic",
];

crate::native::inputs::fields! {
    Message {
        content,
        finish_reason,
        role,
        timestamp,
        tool_calls,
    }
    Msg {
        display_kind,
        role,
        timestamp,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        call_id || "",
        function || {},
        id,
    }
    Part {
        text,
    }
    Row {
        display_metadata,
        role,
    }
    ToolResult {
        content => "",
        tool_call_id || "",
    }
}

pub const AUTO_FOCUS_MAX_TURNS: usize = 3;
pub const AUTO_FOCUS_TURN_MAX_CHARS: usize = 260;
pub const AUTO_FOCUS_MAX_CHARS: usize = 700;
pub const ACTIVE_TASK_MAX_CHARS: usize = 1400;
pub const MAX_TAIL_MESSAGE_FLOOR: usize = 8;
pub const DANGEROUS_CONFIRMATION_EXPIRY_SECONDS: f64 = 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        role,
    }
}

crate::native::inputs::required! {
    Part {
        text,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        tool_calls ["tool_calls"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Call {
        id_or_call_id ["id", "call_id"],
    }
    Message {
        tool_calls_or_finish_reason ["tool_calls", "finish_reason"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Carrier {
        content,
        role,
        tool_calls,
    }
    Following {
        content,
    }
    Inflight {
        content,
    }
    Message {
        api_content,
    }
    Prior {
        role,
    }
    Replay {
        content,
    }
}

crate::native::inputs::edits! {
    Replay {
        pop_timestamp remove ["timestamp"] => null,
    }
}

crate::native::inputs::assign! {
    Carrier {
        set_api_content ["api_content"],
        set_content ["content"],
        set_role ["role"] => "user",
    }
    Following {
        set_api_content ["api_content"],
        set_content ["content"],
    }
    Notice {
        set_projected_orphan ["_projected_orphan"] => true,
    }
    Redacted {
        set_content ["content"],
    }
    Replay {
        set_api_content ["api_content"],
        set_content ["content"],
        set_display_metadata ["display_metadata"],
    }
    Row {
        set_display_metadata ["display_metadata"],
    }
}

crate::native::inputs::checks! {
    Carrier {
        has_tool_calls ["tool_calls"] truthy,
        role_is_user ["role"] eq => "user",
    }
    Last {
        role_is_assistant ["role"] eq => "assistant",
    }
    Message {
        finish_reason_is_stop ["finish_reason"] eq => "stop",
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
    }
    Msg {
        has_display_kind ["display_kind"] truthy,
        has_tool_calls ["tool_calls"] truthy,
        role_is_assistant ["role"] eq => "assistant",
        role_is_not_assistant ["role"] ne => "assistant",
        role_is_not_system ["role"] ne => "system",
        role_is_not_user ["role"] ne => "user",
        role_is_tool ["role"] eq => "tool",
        role_is_user ["role"] eq => "user",
    }
    Prior {
        role_is_not_user ["role"] ne => "user",
    }
}

crate::native::inputs::normalized! {
    Message {
        content_strip ["content"] trim false false,
    }
    Msg {
        content_strip ["content"] trim false false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn skip_tool_exchange_without_mutating_history() {
        let rows = [
            json!({"role":"user","_db_persisted":true}),
            json!({"role":"assistant","tool_calls":[{}]}),
            json!({"role":"tool"}),
        ];
        assert_eq!(last_template_visible_role(&rows), Some("user"));
        assert!(fresh_compaction_message_copy(&rows[0])
            .get("_db_persisted")
            .is_none());
        assert_eq!(rows[0]["_db_persisted"], true);
    }
}
