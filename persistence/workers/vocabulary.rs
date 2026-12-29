//! Worker wire keys and receipt limits.
pub const CHILD_SEPARATOR: &str = "/child:";
pub const WORKER_MESSAGE_FIELDS: &[&str] = &[
    "role",
    "content",
    "tool_name",
    "tool_calls",
    "tool_call_id",
    "token_count",
    "finish_reason",
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
    "platform_message_id",
    "message_id",
    "observed",
    "effect_disposition",
    "_compressed_summary",
    "timestamp",
    "api_content",
    "display_kind",
    "display_metadata",
    "_row_id",
    "_canonical_content",
    "_db_row_snapshot",
    "_canonical_row",
    "data_use",
    "_submit_row_session_id",
    "_merged_turn_prefix",
    "message_uid",
    "_absorbed_message_uids",
    "_tool_call_uids",
    "_tool_call_uid",
    "_merged_durable_rows",
    "_unnamed_durable_rows",
    "_retired_durable_rows",
    "_restored_from_store",
    "_tool_write_retry",
    "_absorbed_row_ids",
];
pub const HANDOFF_MESSAGE_FIELDS: &[&str] = &[
    "role",
    "content",
    "tool_name",
    "tool_calls",
    "tool_call_id",
    "token_count",
    "finish_reason",
    "reasoning",
    "reasoning_content",
    "reasoning_details",
    "codex_reasoning_items",
    "codex_message_items",
    "platform_message_id",
    "message_id",
    "observed",
    "effect_disposition",
    "_compressed_summary",
    "timestamp",
    "api_content",
    "display_kind",
    "display_metadata",
    "_row_id",
    "_canonical_content",
    "_db_row_snapshot",
    "_canonical_row",
    "data_use",
    "_submit_row_session_id",
    "_merged_turn_prefix",
    "message_uid",
    "_absorbed_message_uids",
    "_tool_call_uids",
    "_tool_call_uid",
    "_merged_durable_rows",
    "_unnamed_durable_rows",
    "_retired_durable_rows",
    "_restored_from_store",
    "_tool_write_retry",
    "_absorbed_row_ids",
    "_compressed_summary_has_user_turn",
];
pub const ROW_ANNOTATION_KEYS: &[&str] = &[
    "_row_id",
    "timestamp",
    "_db_row_snapshot",
    "_canonical_row",
    "message_uid",
    "_tool_call_uids",
    "_tool_call_uid",
];
pub const USAGE_ANCHOR_MODEL_CONFIG_KEY: &str = "_usage_anchor";
pub const CONTEXT_ROUTE_MODEL_CONFIG_KEY: &str = "_context_route";
pub const PROACTIVE_PRUNE_REARM_MODEL_CONFIG_KEY: &str = "_proactive_prune_rearm_tokens";
pub const PROACTIVE_PRUNE_COLD_CREDIT_MODEL_CONFIG_KEY: &str = "_proactive_prune_cold_credit";
pub const ANTHROPIC_REJECTED_THINKING_MODEL_CONFIG_KEY: &str = "_anthropic_rejected_thinking";
pub const WORKTREES_MODEL_CONFIG_KEY: &str = "_worktrees";
pub const FALLBACK_PROBE_AT_MODEL_CONFIG_KEY: &str = "_fallback_probe_at";
pub const CODEX_THREAD_ID_MODEL_CONFIG_KEY: &str = "codex_thread_id";
pub const REASONING_REJECTED_CARRIERS_MODEL_CONFIG_KEY: &str = "reasoning_rejected_carriers";
pub const PREPARED_SUMMARY_MODEL_CONFIG_KEY: &str = "_prepared_compaction_summary";
pub const SIDECAR_KEYS: &[&str] = &[
    "_usage_anchor",
    "_context_route",
    "_proactive_prune_rearm_tokens",
    "_proactive_prune_cold_credit",
    "_anthropic_rejected_thinking",
    "_worktrees",
    "_fallback_probe_at",
    "codex_thread_id",
    "reasoning_rejected_carriers",
    "_prepared_compaction_summary",
];
pub const WORKER_CONSTRUCTOR_CONFIG_KEYS: &[&str] = &[
    "max_iterations",
    "max_tokens",
    "reasoning_config",
    "yolo_mode",
];
pub const RECEIPT_PAYLOAD_MAX_BYTES: usize = 67108864;
pub const RECEIPT_RESULT_MAX_BYTES: usize = 394264576;
pub const RECEIPT_ANNOTATION_PAGE_BYTES: usize = 4194304;
use serde_json::Value;
/// Preserve positional correspondence even for entirely unpersisted rows.
pub fn row_annotations(messages: &[Value]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| {
            Value::Object(
                ROW_ANNOTATION_KEYS
                    .iter()
                    .map(|&k| (k.to_owned(), m[k].clone()))
                    .collect(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handoff_and_annotations() {
        assert!(WORKER_MESSAGE_FIELDS
            .iter()
            .all(|k| HANDOFF_MESSAGE_FIELDS.contains(k)));
        assert!(!WORKER_MESSAGE_FIELDS.contains(&"_compressed_summary_has_user_turn"));
        assert_eq!(
            HANDOFF_MESSAGE_FIELDS.len(),
            WORKER_MESSAGE_FIELDS.len() + 1
        );
        let rows = row_annotations(&[
            serde_json::json!({"role":"user","_row_id":8}),
            serde_json::json!({}),
        ]);
        assert_eq!(rows[0]["_row_id"], 8);
        assert_eq!(rows[1].as_object().unwrap().len(), 7);
        assert!(rows[1]["timestamp"].is_null());
        assert!(rows[0].get("role").is_none());
    }
}
