//! Typed field lists for messaging hooks.
use super::projection::{self, Event, Field};
use serde_json::Value;

pub fn project(kind: &str, data: &Value) -> Result<Event, &'static str> {
    let (name, fields): (&'static str, &[Field]) = match kind {
        "Inbound" => (
            "Inbound",
            &[
                ("ingress_variant", true, "ingress"),
                ("source_view", true, "map"),
                ("message_id", false, "id"),
                ("text", true, "str"),
                ("kind", false, "str"),
                ("media_descriptors", false, "strings"),
                ("reply_ref", false, "id"),
            ],
        ),
        "Admitted" => (
            "Admitted",
            &[
                ("session_key", true, "str"),
                ("platform", true, "str"),
                ("source_view", true, "map"),
                ("message_id", false, "id"),
                ("text", true, "str"),
            ],
        ),
        "LoopStopped" => (
            "LoopStopped",
            &[
                ("session_key", true, "str"),
                ("platform", true, "str"),
                ("reason", true, "str"),
                ("invalidation_reason", true, "str"),
            ],
        ),
        "Approval" => (
            "Approval",
            &[
                ("session_key", false, "str"),
                ("surface", true, "str"),
                ("command", true, "str"),
                ("description", false, "str"),
                ("pattern_key", false, "str"),
                ("pattern_keys", false, "strings"),
                ("session_id", false, "str"),
                ("turn_id", false, "str"),
                ("tool_call_id", false, "str"),
                ("tool_name", false, "str"),
                ("coalesced", false, "bool"),
                ("request_id", false, "str"),
            ],
        ),
        "ApprovalRequested" => (
            "ApprovalRequested",
            &[
                ("session_key", false, "str"),
                ("surface", true, "str"),
                ("command", true, "str"),
                ("description", false, "str"),
                ("pattern_key", false, "str"),
                ("pattern_keys", false, "strings"),
                ("session_id", false, "str"),
                ("turn_id", false, "str"),
                ("tool_call_id", false, "str"),
                ("tool_name", false, "str"),
                ("coalesced", false, "bool"),
                ("request_id", false, "str"),
            ],
        ),
        "ApprovalReported" => (
            "ApprovalReported",
            &[
                ("session_key", false, "str"),
                ("surface", true, "str"),
                ("command", true, "str"),
                ("description", false, "str"),
                ("pattern_key", false, "str"),
                ("pattern_keys", false, "strings"),
                ("session_id", false, "str"),
                ("turn_id", false, "str"),
                ("tool_call_id", false, "str"),
                ("tool_name", false, "str"),
                ("coalesced", false, "bool"),
                ("request_id", false, "str"),
                ("choice", true, "str"),
                ("decided_by", false, "str"),
                ("cancelled", false, "any"),
            ],
        ),
        "Wait" => (
            "Wait",
            &[
                ("request_id", true, "str"),
                ("kind", true, "str"),
                ("session_id", false, "str"),
                ("session_key", false, "str"),
                ("platform", false, "str"),
                ("prompt", true, "str"),
                ("questions", false, "questions"),
            ],
        ),
        "HumanWaitStarted" => (
            "HumanWaitStarted",
            &[
                ("request_id", true, "str"),
                ("kind", true, "str"),
                ("session_id", false, "str"),
                ("session_key", false, "str"),
                ("platform", false, "str"),
                ("prompt", true, "str"),
                ("questions", false, "questions"),
            ],
        ),
        "HumanWaitEnded" => (
            "HumanWaitEnded",
            &[
                ("request_id", true, "str"),
                ("kind", true, "str"),
                ("session_id", false, "str"),
                ("session_key", false, "str"),
                ("platform", false, "str"),
                ("prompt", true, "str"),
                ("questions", false, "questions"),
                ("outcome", true, "str"),
            ],
        ),
        "Prompt" => (
            "Prompt",
            &[
                ("session_id", true, "str"),
                ("kind", true, "str"),
                ("prompt_id", true, "id"),
                ("execution_generation", false, "id"),
            ],
        ),
        "PromptOpened" => (
            "PromptOpened",
            &[
                ("session_id", true, "str"),
                ("kind", true, "str"),
                ("prompt_id", true, "id"),
                ("execution_generation", false, "id"),
                ("redacted_params", true, "map"),
            ],
        ),
        "PromptSettled" => (
            "PromptSettled",
            &[
                ("session_id", true, "str"),
                ("kind", true, "str"),
                ("prompt_id", true, "id"),
                ("execution_generation", false, "id"),
                ("reason", true, "str"),
            ],
        ),
        "RoomActivity" => (
            "RoomActivity",
            &[
                ("room_id", true, "str"),
                ("thread_id", true, "str"),
                ("member_id", true, "str"),
                ("turn_id", false, "str"),
                ("task_id", false, "str"),
                ("execution_generation", false, "id"),
                ("kind", true, "str"),
                ("seq", false, "int"),
                ("payload_view", true, "map"),
            ],
        ),
        "Transcribing" => (
            "Transcribing",
            &[
                ("provider", true, "str"),
                ("model", false, "str"),
                ("language", false, "str"),
                ("prompt", false, "str"),
                ("source", false, "str"),
            ],
        ),
        "PlatformEvent" => (
            "PlatformEvent",
            &[
                ("platform", true, "str"),
                ("event_type", true, "str"),
                ("payload_view", true, "map"),
            ],
        ),
        "CommandSeen" => (
            "CommandSeen",
            &[
                ("surface", true, "str"),
                ("command", true, "str"),
                ("alias_used", true, "str"),
                ("args_raw", true, "str"),
                ("session_key", false, "str"),
                ("platform", false, "str"),
            ],
        ),
        _ => return Err("unknown messaging event"),
    };
    projection::project(name, data, fields)
}
