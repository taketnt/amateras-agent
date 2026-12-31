#[derive(serde::Deserialize)]
pub struct OpenRequest {
    pub id: String,
    pub method: String,
    pub params: serde_json::Value,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    use crate::contracts::connectors_operation::wire as connectors_operation;
    wire_type!(
        AutoContinue,
        Object(
            &[
                required("attempt", &Integer),
                required("interrupted_at", &Number)
            ],
            false
        )
    );
    wire_type!(
        CompressionSummary,
        Object(
            &[
                optional("noop", &Boolean),
                optional("aborted", &Boolean),
                optional("refused_would_grow", &Union(&[Boolean, Null])),
                optional("fallback_used", &Union(&[Boolean, Null])),
                optional("headline", &Text),
                optional("token_line", &Text),
                optional("note", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        ContextCategory,
        Object(
            &[
                required("color", &Text),
                required("id", &Text),
                required("label", &Text),
                required("tokens", &Integer)
            ],
            false
        )
    );
    wire_type!(
        ContextFileSource,
        Object(
            &[
                required("label", &Text),
                required("path", &Text),
                required("chars", &Integer),
                required("est_tokens", &Integer),
                required("loaded", &Boolean),
                required("status", &Text)
            ],
            false
        )
    );
    wire_type!(
        CorrectionStatus,
        Strings(&["queued", "redirected", "rejected"])
    );
    wire_type!(
        InflightTurn,
        Object(
            &[
                optional("assistant", &Text),
                optional("streaming", &Boolean),
                optional("user", &Text),
                optional("display_kind", &Union(&[Text, Null])),
                optional("display_metadata", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("corrections", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "correction_offsets",
                    &Union(&[List(&Integer, usize::MAX), Null])
                ),
                optional("error", &Union(&[Text, Null])),
                optional("status", &Union(&[Text, Null])),
                optional("recoverable", &Union(&[Boolean, Null])),
                optional("error_surface", &Union(&[Map(&Any, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        InterruptStatus,
        Strings(&["interrupted", "not_interrupted"])
    );
    wire_type!(
        LiveSessionStatus,
        Strings(&[
            "idle",
            "starting",
            "waiting",
            "working",
            "streaming",
            "resuming"
        ])
    );
    wire_type!(
        LlmOneshotParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("template", &Union(&[Text, Null])),
                optional("instructions", &Union(&[Text, Null])),
                optional("input", &Union(&[Text, Null])),
                optional("variables", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("task", &Union(&[Text, Null])),
                optional("temperature", &Union(&[Number, Null])),
                optional("max_tokens", &Union(&[Integer, Null])),
                optional("session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(LlmOneshotResult, Object(&[required("text", &Text)], false));
    wire_type!(
        OpenRequestEntry,
        Object(
            &[
                required("id", &Text),
                required("method", &Text),
                required("params", &Map(&Any, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        PromptCacheWindow,
        Object(
            &[
                required("guaranteed_until", &Union(&[Number, Null])),
                required("estimated_until", &Union(&[Number, Null])),
                required("tier", &Union(&[Text, Null])),
                required("confidence", &Text),
                required("reason", &Text),
                optional("refreshed_at", &Union(&[Number, Null])),
                optional("coverage", &Map(&Number, usize::MAX)),
                optional("warming_off", &Boolean),
                optional("tier_pending", &Boolean),
                optional("learned", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(QueuedPrompt, Object(&[required("user", &Text)], false));
    wire_type!(
        SeedMessage,
        Object(
            &[
                required("role", &Text),
                optional("content", &Union(&[Text, Null])),
                optional("text", &Union(&[Text, Null])),
                optional("display_kind", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        SessionActivateParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("cols", &Union(&[Integer, Null])),
                optional("omit_messages", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        SessionActivateResult,
        Object(
            &[
                required("session_id", &Text),
                required("message_count", &Integer),
                required(
                    "messages",
                    &List(&Named(&common::TranscriptMessage::MODEL), usize::MAX)
                ),
                required("info", &Named(&common::SessionLiveInfo::MODEL)),
                optional("stored_session_id", &Union(&[Text, Null])),
                optional("resumed", &Union(&[Text, Null])),
                optional("session_key", &Union(&[Text, Null])),
                optional("messages_omitted", &Union(&[Boolean, Null])),
                optional("hydrating", &Union(&[Boolean, Null])),
                optional("running", &Union(&[Boolean, Null])),
                optional("turn_started_at", &Union(&[Number, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("status", &Union(&[Text, Null])),
                optional("inflight", &Union(&[Named(&InflightTurn::MODEL), Null])),
                optional("queued", &Union(&[Named(&QueuedPrompt::MODEL), Null])),
                optional(
                    "pending_approval",
                    &Union(&[Named(&common::PendingApproval::MODEL), Null])
                ),
                optional(
                    "open_requests",
                    &Union(&[List(&Named(&OpenRequestEntry::MODEL), usize::MAX), Null])
                ),
                optional(
                    "pending_connection",
                    &Union(&[
                        Named(&connectors_operation::ConnectionRequestPayload::MODEL),
                        Null
                    ])
                ),
                optional("todo_state", &Union(&[Named(&TodoState::MODEL), Null])),
                optional(
                    "auto_continue",
                    &Union(&[Named(&AutoContinue::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        SessionActiveItem,
        Object(
            &[
                required("current", &Boolean),
                required("id", &Text),
                required("last_active", &Number),
                required("message_count", &Integer),
                required("model", &Text),
                required("preview", &Text),
                required("session_key", &Text),
                optional("source", &Union(&[Text, Null])),
                required("started_at", &Number),
                required("status", &Named(&LiveSessionStatus::MODEL)),
                required("title", &Text),
                optional("turn_started_at", &Union(&[Number, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionActiveListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("current_session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionActiveListResult,
        Object(
            &[required(
                "sessions",
                &List(&Named(&SessionActiveItem::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        SessionArchiveParams,
        Object(
            &[
                optional("session_id", &Union(&[Text, Null])),
                optional("session_key", &Union(&[Text, Null])),
                optional("archived", &Boolean),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionArchiveResult,
        Object(
            &[
                required("archived", &Boolean),
                required("session_key", &Text)
            ],
            false
        )
    );
    wire_type!(
        SessionBranchParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("count", &Union(&[Integer, Null])),
                optional("idempotency_key", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionBranchResult,
        Object(
            &[
                required("session_id", &Text),
                required("stored_session_id", &Text),
                required("title", &Text),
                required("parent", &Text),
                required("message_count", &Integer),
                required(
                    "messages",
                    &List(&Named(&common::TranscriptMessage::MODEL), usize::MAX)
                ),
                required("info", &Named(&common::SessionLiveInfo::MODEL))
            ],
            false
        )
    );
    wire_type!(
        SessionBranchStoredParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("parent_session_id", &BoundedText(1, usize::MAX)),
                optional("cols", &Union(&[Integer, Null])),
                optional("source", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("idempotency_key", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionBranchStoredResult,
        Object(
            &[
                required("session_id", &Text),
                required("stored_session_id", &Text),
                required("message_count", &Integer),
                required("messages_omitted", &Boolean),
                required("info", &Named(&common::SessionLiveInfo::MODEL))
            ],
            false
        )
    );
    wire_type!(
        SessionBranchWholeParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("idempotency_key", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionBranchWholeResult,
        Object(
            &[
                required("session_id", &Text),
                required("stored_session_id", &Text),
                required("title", &Text),
                required("parent", &Text),
                required("message_count", &Integer),
                required("messages_omitted", &Boolean),
                required("info", &Named(&common::SessionLiveInfo::MODEL))
            ],
            false
        )
    );
    wire_type!(
        SessionCloseParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("reset_to_session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionCloseResult,
        Object(
            &[
                required("closed", &Boolean),
                optional("messages", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        SessionCompressParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("focus_topic", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionCompressResult,
        Object(
            &[
                optional("status", &Union(&[Text, Null])),
                optional("removed", &Union(&[Integer, Null])),
                optional("before_messages", &Union(&[Integer, Null])),
                optional("after_messages", &Union(&[Integer, Null])),
                optional("before_tokens", &Union(&[Integer, Null])),
                optional("after_tokens", &Union(&[Integer, Null])),
                optional(
                    "summary",
                    &Union(&[Named(&CompressionSummary::MODEL), Null])
                ),
                optional("usage", &Union(&[Named(&common::Usage::MODEL), Null])),
                optional(
                    "info",
                    &Union(&[Named(&common::SessionLiveInfo::MODEL), Null])
                ),
                optional(
                    "messages",
                    &Union(&[
                        List(&Named(&common::TranscriptMessage::MODEL), usize::MAX),
                        Null
                    ])
                ),
                optional("compressed", &Union(&[Boolean, Null])),
                optional("lock_held", &Union(&[Boolean, Null])),
                optional("message", &Union(&[Text, Null])),
                optional("turn_isolation", &Union(&[Boolean, Null])),
                optional("host_ack", &Union(&[Map(&Any, usize::MAX), Null]))
            ],
            true
        )
    );
    wire_type!(
        SessionContextBreakdownParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionContextBreakdownResult,
        Object(
            &[
                required(
                    "categories",
                    &List(&Named(&ContextCategory::MODEL), usize::MAX)
                ),
                required("context_max", &Integer),
                required("context_percent", &Integer),
                required("context_used", &Integer),
                required("estimated_total", &Integer),
                required("context_estimated", &Boolean),
                required("context_source", &Text),
                required("model", &Text),
                optional(
                    "context_files",
                    &List(&Named(&ContextFileSource::MODEL), usize::MAX)
                ),
                optional(
                    "prompt_cache",
                    &Union(&[Named(&PromptCacheWindow::MODEL), Null])
                ),
                optional(
                    "prompt_cache_miss",
                    &Union(&[Named(&common::PromptCacheMiss::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        SessionCorrectionParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("text", &Text),
                optional(
                    "attachments",
                    &Union(&[List(&Map(&Text, usize::MAX), usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        SessionCorrectionResult,
        Object(
            &[
                required("status", &Named(&CorrectionStatus::MODEL)),
                required("text", &Text)
            ],
            false
        )
    );
    wire_type!(
        SessionCreateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("cols", &Union(&[Integer, Null])),
                optional("source", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("cwd_explicit", &Union(&[Boolean, Null])),
                optional(
                    "messages",
                    &Union(&[List(&Named(&SeedMessage::MODEL), usize::MAX), Null])
                ),
                optional("parent_session_id", &Union(&[Text, Null])),
                optional("title", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional("reasoning_effort", &Union(&[Text, Null])),
                optional("fast", &Union(&[Boolean, Null])),
                optional("service_tier", &Union(&[Text, Null])),
                optional("close_on_disconnect", &Boolean),
                optional("hidden", &Boolean),
                optional("room_plumbing", &Boolean),
                optional("follow_profile_config", &Boolean),
                optional("idempotency_key", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionCreateResult,
        Object(
            &[
                required("session_id", &Text),
                required("stored_session_id", &Text),
                required("message_count", &Integer),
                required(
                    "messages",
                    &List(&Named(&common::TranscriptMessage::MODEL), usize::MAX)
                ),
                required("info", &Named(&common::SessionLiveInfo::MODEL))
            ],
            false
        )
    );
    wire_type!(
        SessionCwdSetParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("cwd", &Text)
            ],
            false
        )
    );
    wire_type!(
        SessionCwdSetResult,
        Object(
            &[
                optional("model", &Text),
                optional("provider", &Text),
                optional("reasoning_effort", &Text),
                optional("reasoning_effort_wire", &Text),
                optional("service_tier", &Text),
                optional("fast", &Boolean),
                optional("yolo", &Boolean),
                optional("approval_mode", &Text),
                optional("tools", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("skills", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("cwd", &Text),
                optional("branch", &Union(&[Text, Null])),
                optional(
                    "project",
                    &Union(&[Named(&common::ProjectRef::MODEL), Null])
                ),
                optional("terminal_backend", &Text),
                optional("personality", &Text),
                optional("running", &Boolean),
                optional("turn_started_at", &Union(&[Number, Null])),
                optional("title", &Text),
                optional("stored_session_id", &Text),
                optional("desktop_contract", &Union(&[Integer, Text, Null])),
                optional("version", &Text),
                optional("release_date", &Text),
                optional("update_behind", &Union(&[Any, Null])),
                optional("update_command", &Text),
                optional("usage", &Union(&[Named(&common::Usage::MODEL), Null])),
                optional("profile_name", &Union(&[Text, Null])),
                optional(
                    "mcp_servers",
                    &List(&Named(&common::McpServerStatus::MODEL), usize::MAX)
                ),
                optional("system_prompt", &Union(&[Text, Null])),
                optional("credential_warning", &Union(&[Text, Null])),
                optional("lazy", &Union(&[Boolean, Null]))
            ],
            true
        )
    );
    wire_type!(
        SessionDeleteParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionDeleteResult,
        Object(&[required("deleted", &Text)], false)
    );
    wire_type!(
        SessionEventsSinceParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("last_seen", &Union(&[Integer, Null])),
                optional("replay_epoch", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionEventsSinceResult,
        Object(
            &[
                required("events", &List(&Map(&Any, usize::MAX), usize::MAX)),
                required("latest_seq", &Integer),
                required("truncated", &Boolean),
                required("count", &Integer),
                required("epoch", &Text),
                required(
                    "open_requests",
                    &List(&Named(&OpenRequestEntry::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        SessionEventsStatsParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        SessionEventsStatsResult,
        Object(
            &[
                required("sessions", &Integer),
                required("events", &Integer),
                required("bytes", &Integer),
                required("max_per_session", &Integer),
                required("max_bytes_per_session", &Integer),
                required("max_bytes_process", &Integer)
            ],
            false
        )
    );
    wire_type!(
        SessionHistoryParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionHistoryResult,
        Object(
            &[
                required("count", &Integer),
                required(
                    "messages",
                    &List(&Named(&common::TranscriptMessage::MODEL), usize::MAX)
                ),
                optional("fork_after_row_id", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionInterruptParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("expected_hosted_task_id", &Union(&[Text, Null])),
                optional("resume", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionInterruptResult,
        Object(
            &[
                required("status", &Named(&InterruptStatus::MODEL)),
                optional("interrupted", &Union(&[Boolean, Null])),
                optional("turn_isolation", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("title", &Union(&[Text, Null])),
                optional("limit", &Union(&[Integer, Null])),
                optional("include_hidden", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        SessionListResult,
        Object(
            &[required(
                "sessions",
                &List(&Named(&SessionListRow::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        SessionListRow,
        Object(
            &[
                required("id", &Text),
                optional("resolved_id", &Union(&[Text, Null])),
                optional("title", &Text),
                optional("preview", &Text),
                optional("started_at", &Number),
                optional("message_count", &Integer),
                optional("live_message_count", &Union(&[Integer, Null])),
                optional("source", &Text),
                optional("_lineage_root_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionMostRecentParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        SessionMostRecentResult,
        Object(
            &[
                required("session_id", &Union(&[Text, Null])),
                optional("title", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("source", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionResumeParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("cols", &Union(&[Integer, Null])),
                optional("source", &Union(&[Text, Null])),
                optional("lazy", &Boolean),
                optional("defer_history", &Boolean),
                optional("omit_messages", &Boolean),
                optional("eager_build", &Boolean),
                optional("close_on_disconnect", &Boolean),
                optional("inline_images", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        SessionResumeResult,
        Object(
            &[
                required("session_id", &Text),
                required("message_count", &Integer),
                required(
                    "messages",
                    &List(&Named(&common::TranscriptMessage::MODEL), usize::MAX)
                ),
                required("info", &Named(&common::SessionLiveInfo::MODEL)),
                optional("stored_session_id", &Union(&[Text, Null])),
                optional("resumed", &Union(&[Text, Null])),
                optional("session_key", &Union(&[Text, Null])),
                optional("messages_omitted", &Union(&[Boolean, Null])),
                optional("hydrating", &Union(&[Boolean, Null])),
                optional("running", &Union(&[Boolean, Null])),
                optional("turn_started_at", &Union(&[Number, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("status", &Union(&[Text, Null])),
                optional("inflight", &Union(&[Named(&InflightTurn::MODEL), Null])),
                optional("queued", &Union(&[Named(&QueuedPrompt::MODEL), Null])),
                optional(
                    "pending_approval",
                    &Union(&[Named(&common::PendingApproval::MODEL), Null])
                ),
                optional(
                    "open_requests",
                    &Union(&[List(&Named(&OpenRequestEntry::MODEL), usize::MAX), Null])
                ),
                optional(
                    "pending_connection",
                    &Union(&[
                        Named(&connectors_operation::ConnectionRequestPayload::MODEL),
                        Null
                    ])
                ),
                optional("todo_state", &Union(&[Named(&TodoState::MODEL), Null])),
                optional(
                    "auto_continue",
                    &Union(&[Named(&AutoContinue::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        SessionSaveParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionSaveResult,
        Object(&[optional("file", &Union(&[Text, Null]))], true)
    );
    wire_type!(
        SessionSetHiddenParams,
        Object(
            &[
                required("session_id", &Text),
                required("hidden", &Boolean),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionSetHiddenResult,
        Object(
            &[required("hidden", &Boolean), required("session_key", &Text)],
            false
        )
    );
    wire_type!(
        SessionStatusParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionStatusResult,
        Object(&[required("output", &Text)], false)
    );
    wire_type!(
        SessionTitleParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("title", &Union(&[Text, Null])),
                optional("voice_chat", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionTitleResult,
        Object(
            &[
                required("title", &Text),
                optional("session_key", &Union(&[Text, Null])),
                optional("pending", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionUndoParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("intent", &Union(&[Named(&UndoIntent::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionUndoResult,
        Object(
            &[
                required("removed", &Integer),
                optional(
                    "undo_hint",
                    &Union(&[Named(&common::UndoRollbackHint::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        SessionUsageParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionUsageResult,
        Object(
            &[
                optional("model", &Text),
                optional("input", &Integer),
                optional("output", &Integer),
                optional("reasoning", &Integer),
                optional("prompt", &Integer),
                optional("completion", &Integer),
                optional("total", &Integer),
                optional("calls", &Integer),
                optional("compressions", &Union(&[Integer, Null])),
                optional("context_used", &Union(&[Integer, Null])),
                optional("context_max", &Union(&[Integer, Null])),
                optional("context_percent", &Union(&[Integer, Null])),
                optional("context_source", &Union(&[Text, Null])),
                optional("context_estimated", &Union(&[Boolean, Null])),
                optional("cache_hit_pct", &Union(&[Integer, Null])),
                optional("cache_read", &Union(&[Integer, Null])),
                optional("cache_write", &Union(&[Integer, Null])),
                optional("avg_latency_s", &Union(&[Number, Null])),
                optional("avg_tps", &Union(&[Number, Null])),
                optional("active_subagents", &Union(&[Integer, Null])),
                optional("cache_warm_until", &Union(&[Number, Null])),
                optional(
                    "cache_miss",
                    &Union(&[Named(&common::PromptCacheMiss::MODEL), Null])
                )
            ],
            true
        )
    );
    wire_type!(
        SessionWorkspaceMoveParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_key", &Text),
                required("cwd", &Text)
            ],
            false
        )
    );
    wire_type!(
        SessionWorkspaceMoveResult,
        Object(
            &[
                required("cwd", &Text),
                optional("branch", &Union(&[Text, Null])),
                optional("git_repo_root", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SpawnTreeEntry,
        Object(
            &[
                required("path", &Text),
                optional("session_id", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("finished_at", &Union(&[Number, Null])),
                optional("label", &Text),
                optional("count", &Integer)
            ],
            true
        )
    );
    wire_type!(
        SpawnTreeListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null])),
                optional("cross_session", &Boolean),
                optional("limit", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        SpawnTreeListResult,
        Object(
            &[required(
                "entries",
                &List(&Named(&SpawnTreeEntry::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        SpawnTreeLoadParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("path", &Text)
            ],
            false
        )
    );
    wire_type!(
        SpawnTreeLoadResult,
        Object(
            &[
                optional("session_id", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("finished_at", &Union(&[Number, Null])),
                optional("label", &Union(&[Text, Null])),
                optional("subagents", &List(&Map(&Any, usize::MAX), usize::MAX))
            ],
            true
        )
    );
    wire_type!(
        SpawnTreeSaveParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("subagents", &List(&Map(&Any, usize::MAX), usize::MAX)),
                optional("session_id", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("finished_at", &Union(&[Number, Null])),
                optional("label", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SpawnTreeSaveResult,
        Object(
            &[required("path", &Text), required("session_id", &Text)],
            false
        )
    );
    wire_type!(
        TodoState,
        Object(
            &[
                required("todos", &List(&Map(&Any, usize::MAX), usize::MAX)),
                required("revision", &Integer)
            ],
            false
        )
    );
    wire_type!(UndoIntent, Strings(&["retry", "undo"]));
}
