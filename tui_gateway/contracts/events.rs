#[derive(serde::Deserialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: String,
    pub session_id: Option<String>,
    pub payload: serde_json::Value,
}
#[derive(serde::Deserialize)]
pub struct MessageDelta {
    pub text: String,
    pub turn_id: Option<String>,
    pub offset: Option<u64>,
}
#[derive(serde::Deserialize)]
pub struct ApprovalRequest {
    pub prompt_id: String,
    pub execution_generation: u64,
    pub command: Option<String>,
    pub description: Option<String>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    use crate::contracts::config_free_tier_control::wire as config_free_tier_control;
    wire_type!(AgentPrintPayload, Object(&[required("text", &Text)], false));
    wire_type!(
        ApprovalCancelledPayload,
        Object(
            &[
                required("session_id", &Text),
                required("stored_session_id", &Text),
                required("reason", &Text),
                required("cancelled_count", &Integer),
                required("request_ids", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        BrowserProgressPayload,
        Object(
            &[required("message", &Text), required("level", &Text)],
            false
        )
    );
    wire_type!(ChangeSignalPayload, Object(&[], true));
    wire_type!(
        ErrorPayload,
        Object(
            &[
                required("message", &Text),
                optional("code", &Union(&[Text, Null])),
                optional(
                    "error_surface",
                    &Union(&[Named(&ErrorSurface::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ErrorSurface,
        Object(
            &[
                required("layer", &Text),
                required("code", &Text),
                required("retryable", &Boolean),
                optional("provider", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("resets_at", &Union(&[Number, Null])),
                optional("org_id", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        GatewayReadyPayload,
        Object(
            &[
                required("skin", &Named(&SkinPayload::MODEL)),
                required("change_events", &Boolean),
                required("replay_epoch", &Text),
                optional("heartbeat", &Union(&[Boolean, Null])),
                optional("session_authority", &Union(&[Boolean, Null])),
                optional("reply_surface", &Union(&[Boolean, Null])),
                optional("skin_etag", &Text),
                optional("skin_profile", &Union(&[Text, Null])),
                optional(
                    "profile_skins",
                    &Union(&[Map(&Named(&SkinPayload::MODEL), usize::MAX), Null])
                ),
                optional("resumed_handshake", &Union(&[Boolean, Null])),
                optional("replay_paging", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsChangedPayload,
        Object(
            &[
                optional("room_ids", &Union(&[List(&Text, usize::MAX), Null])),
                optional("broadcast_id", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        MessageCompletePayload,
        Object(
            &[
                optional("text", &Union(&[Text, Any])),
                optional("usage", &Union(&[Named(&common::Usage::MODEL), Null])),
                optional("status", &Union(&[Named(&TurnStatus::MODEL), Null])),
                optional("reasoning", &Union(&[Text, Null])),
                optional("warning", &Union(&[Text, Null])),
                optional("response_previewed", &Union(&[Boolean, Null])),
                optional("response_reused", &Union(&[Boolean, Null])),
                optional("response_transformed", &Union(&[Boolean, Null])),
                optional("failure_reason", &Union(&[Text, Null])),
                optional("rendered", &Union(&[Text, Null])),
                optional("error", &Union(&[Text, Null])),
                optional("recoverable", &Union(&[Boolean, Null])),
                optional(
                    "error_surface",
                    &Union(&[Named(&ErrorSurface::MODEL), Null])
                ),
                optional("partial", &Union(&[Boolean, Null])),
                optional(
                    "persisted_turn",
                    &Union(&[Named(&PersistedTurn::MODEL), Null])
                ),
                optional("paused", &Union(&[Boolean, Null])),
                optional("unsaved", &Union(&[Text, Null])),
                optional("runtime_footer", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        MessageDeltaPayload,
        Object(
            &[
                required("text", &Union(&[Text, Null])),
                optional("rendered", &Union(&[Text, Null])),
                optional("verbose", &Union(&[Boolean, Null])),
                optional("turn_id", &Union(&[Text, Null])),
                optional("segment", &Union(&[Integer, Null])),
                optional("offset", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        MessageInterimPayload,
        Object(
            &[
                required("text", &Text),
                required("already_streamed", &Boolean),
                optional("turn_id", &Union(&[Text, Null])),
                optional("segment", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        MessageReactionPayload,
        Object(
            &[
                required("row_id", &Integer),
                required(
                    "reactions",
                    &List(&Named(&common::MessageReaction::MODEL), usize::MAX)
                ),
                required("role", &Text)
            ],
            false
        )
    );
    wire_type!(
        MessageStartPayload,
        Object(
            &[
                optional("display_kind", &Union(&[Text, Null])),
                optional("display_text", &Union(&[Text, Null])),
                optional("notification_category", &Union(&[Text, Null])),
                optional("text", &Union(&[Text, Null])),
                optional("turn_id", &Union(&[Text, Null])),
                optional("user_text", &Union(&[Text, Null])),
                optional(
                    "user_attachment_refs",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional("user_submission_id", &Union(&[Text, Null])),
                optional("user_prompt_deferred", &Union(&[Boolean, Null])),
                optional("user_prompt_batch", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        MoaAggregatingPayload,
        Object(&[required("aggregator", &Text)], false)
    );
    wire_type!(
        MoaPhasePayload,
        Object(
            &[
                required("phase", &Text),
                optional("refs_done", &Union(&[Integer, Null])),
                optional("refs_total", &Union(&[Integer, Null])),
                optional("aggregator", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        MoaProgressPayload,
        Object(
            &[
                required("label", &Text),
                required("refs_done", &Integer),
                required("refs_total", &Integer)
            ],
            false
        )
    );
    wire_type!(
        MoaReferencePayload,
        Object(
            &[
                required("label", &Text),
                required("text", &Text),
                optional("index", &Union(&[Integer, Null])),
                optional("count", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(NoticePayload, Object(&[required("message", &Text)], false));
    wire_type!(
        NotificationClearPayload,
        Object(
            &[
                required("key", &Text),
                optional("scope", &Union(&[Strings(&["session", "account"]), Null]))
            ],
            false
        )
    );
    wire_type!(
        NotificationShowPayload,
        Object(
            &[
                required("text", &Text),
                required("level", &Text),
                required("kind", &Text),
                optional("ttl_ms", &Union(&[Integer, Null])),
                optional("key", &Union(&[Text, Null])),
                optional("id", &Union(&[Text, Null])),
                optional("detail", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        PersistedTurn,
        Object(
            &[
                required("row_ids", &List(&Integer, usize::MAX)),
                required("complete", &Boolean),
                optional("user_row_id", &Union(&[Integer, Null])),
                optional("final_assistant_row_id", &Union(&[Integer, Null])),
                optional("user_row_ids", &Union(&[List(&Integer, usize::MAX), Null])),
                optional("submission_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        PluginCardDirectivePayload,
        Object(
            &[
                required("name", &Text),
                optional("attrs", &Map(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        PluginCardPayload,
        Object(
            &[
                required("plugin_id", &Text),
                required("card_id", &Text),
                required("text", &Text),
                optional(
                    "directive",
                    &Union(&[Named(&PluginCardDirectivePayload::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ProfileSessionsChangePayload,
        Object(
            &[
                required("profile", &Text),
                required("seq", &Integer),
                optional("session_ids", &Union(&[List(&Text, usize::MAX), Null])),
                optional("deleted_ids", &Union(&[List(&Text, usize::MAX), Null])),
                optional("full_refresh", &Boolean),
                optional("tree_changed", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ProjectsChangedPayload,
        Object(
            &[
                optional("profiles", &Union(&[List(&Text, usize::MAX), Null])),
                optional("profile_seqs", &Union(&[Map(&Integer, usize::MAX), Null])),
                optional("full_refresh", &Union(&[Boolean, Null])),
                optional("broadcast_id", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        PromptSuggestionPayload,
        Object(
            &[required("text", &Text), required("turn_id", &Text)],
            false
        )
    );
    wire_type!(ReactionPayload, Object(&[required("kind", &Text)], false));
    wire_type!(
        ResumePhaseStatus,
        Strings(&["loading", "complete", "failed"])
    );
    wire_type!(
        ReviewSummaryPayload,
        Object(&[required("text", &Text)], false)
    );
    wire_type!(
        SessionControlUpdatePayload,
        Object(
            &[required(
                "control",
                &Named(&config_free_tier_control::SessionControlSnapshot::MODEL)
            )],
            false
        )
    );
    wire_type!(
        SessionReclaimedPayload,
        Object(
            &[
                required("session_id", &Text),
                required("stored_session_id", &Text),
                required("reason", &Text)
            ],
            false
        )
    );
    wire_type!(
        SessionResumeProgressPayload,
        Object(
            &[
                required("phase", &Text),
                required("status", &Named(&ResumePhaseStatus::MODEL)),
                optional("message_count", &Union(&[Integer, Null])),
                optional("message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionTitlePayload,
        Object(
            &[required("session_id", &Text), required("title", &Text)],
            false
        )
    );
    wire_type!(
        SessionUsagePayload,
        Object(
            &[
                optional("usage", &Union(&[Named(&common::Usage::MODEL), Null])),
                optional("input_tokens", &Union(&[Integer, Null])),
                optional("output_tokens", &Union(&[Integer, Null])),
                optional("cache_read_tokens", &Union(&[Integer, Null])),
                optional("cache_write_tokens", &Union(&[Integer, Null])),
                optional("prompt_tokens", &Union(&[Integer, Null])),
                optional("completion_tokens", &Union(&[Integer, Null])),
                optional("total_tokens", &Union(&[Integer, Null])),
                optional("reasoning_tokens", &Union(&[Integer, Null])),
                optional("api_calls", &Union(&[Integer, Null])),
                optional("last_prompt_tokens", &Union(&[Integer, Null])),
                optional("context_tokens", &Union(&[Integer, Null])),
                optional("context_length", &Union(&[Integer, Null])),
                optional("config_context_length", &Union(&[Integer, Null])),
                optional("context_source", &Union(&[Text, Null])),
                optional("compression_count", &Union(&[Integer, Null])),
                optional("avg_latency_s", &Union(&[Number, Null])),
                optional("tokens_per_s", &Union(&[Number, Null])),
                optional("last_turn_tokens", &Union(&[Integer, Null])),
                optional("rate_limit", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("active_subagents", &Union(&[Integer, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional("fallback_model", &Union(&[Text, Null])),
                optional("prompt_cache_warm_until", &Union(&[Number, Null])),
                optional(
                    "prompt_cache_miss",
                    &Union(&[Named(&common::PromptCacheMiss::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        SessionsChangedPayload,
        Object(
            &[
                optional("profiles", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "changes",
                    &Union(&[
                        List(&Named(&ProfileSessionsChangePayload::MODEL), usize::MAX),
                        Null
                    ])
                ),
                optional("full_refresh", &Union(&[Boolean, Null])),
                optional("broadcast_id", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        SideAgentCompletePayload,
        Object(
            &[
                required("task_id", &Text),
                required("text", &Text),
                optional("question", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SkinPayload,
        Object(
            &[
                optional("name", &Text),
                optional("description", &Text),
                optional("colors", &Map(&Text, usize::MAX)),
                optional("light_colors", &Map(&Text, usize::MAX)),
                optional("dark_colors", &Map(&Text, usize::MAX)),
                optional("branding", &Map(&Text, usize::MAX)),
                optional("banner_logo", &Text),
                optional("banner_hero", &Text),
                optional("tool_prefix", &Text),
                optional("help_header", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        StatusUpdatePayload,
        Object(&[required("kind", &Text), required("text", &Text)], false)
    );
    wire_type!(
        StreamDeltaPayload,
        Object(
            &[
                required("text", &Text),
                optional("rendered", &Union(&[Text, Null])),
                optional("verbose", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        SubagentEventPayload,
        Object(
            &[
                required("goal", &Text),
                required("task_count", &Integer),
                required("task_index", &Integer),
                optional("subagent_id", &Union(&[Text, Null])),
                optional("parent_id", &Union(&[Text, Null])),
                optional("child_session_id", &Union(&[Text, Null])),
                optional("delegation_id", &Union(&[Text, Null])),
                optional("depth", &Union(&[Integer, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("tool_count", &Union(&[Integer, Null])),
                optional("toolsets", &Union(&[List(&Text, usize::MAX), Null])),
                optional("input_tokens", &Union(&[Integer, Null])),
                optional("output_tokens", &Union(&[Integer, Null])),
                optional("reasoning_tokens", &Union(&[Integer, Null])),
                optional("api_calls", &Union(&[Integer, Null])),
                optional("files_read", &Union(&[List(&Text, usize::MAX), Null])),
                optional("files_written", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "output_tail",
                    &Union(&[
                        List(&Named(&SubagentOutputTailEntry::MODEL), usize::MAX),
                        Null
                    ])
                ),
                optional("tool_name", &Union(&[Text, Null])),
                optional("text", &Union(&[Text, Null])),
                optional(
                    "status",
                    &Union(&[Named(&common::SubagentStatus::MODEL), Null])
                ),
                optional("summary", &Union(&[Text, Null])),
                optional("duration_seconds", &Union(&[Number, Null])),
                optional("tool_preview", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SubagentOutputTailEntry,
        Object(
            &[
                required("tool", &Text),
                required("preview", &Text),
                required("is_error", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        TipShowPayload,
        Object(
            &[
                required("selector", &Text),
                required("text", &Text),
                optional("title", &Union(&[Text, Null])),
                optional("side", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        TodoUpdatedPayload,
        Object(
            &[
                required("todos", &List(&Any, usize::MAX)),
                required("revision", &Integer)
            ],
            false
        )
    );
    wire_type!(
        ToolCompletePayload,
        Object(
            &[
                required("tool_id", &Text),
                required("name", &Text),
                optional("args", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("duration_s", &Union(&[Number, Null])),
                optional("result", &Any),
                optional("summary", &Union(&[Text, Null])),
                optional("result_text", &Union(&[Text, Null])),
                optional("inline_diff", &Union(&[Text, Null])),
                optional("todos", &Union(&[List(&Any, usize::MAX), Null])),
                optional("revision", &Union(&[Integer, Null])),
                optional(
                    "labels",
                    &Union(&[List(&Named(&common::ToolLabel::MODEL), usize::MAX), Null])
                ),
                optional("image_path", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ToolGeneratingPayload,
        Object(&[required("name", &Text)], false)
    );
    wire_type!(
        ToolOutputRiskPayload,
        Object(
            &[
                required("tool_id", &Text),
                required("name", &Text),
                required("risk", &Text),
                required("findings", &List(&Text, usize::MAX)),
                required("redacted", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ToolProgressPayload,
        Object(
            &[
                required("tool_id", &Text),
                required("name", &Text),
                required("progress", &Number),
                optional("total", &Union(&[Number, Null])),
                optional("percent", &Union(&[Integer, Null])),
                optional("message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ToolStartPayload,
        Object(
            &[
                required("tool_id", &Text),
                required("name", &Text),
                optional("context", &Union(&[Text, Null])),
                optional("args", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("args_text", &Union(&[Text, Null])),
                optional("preview", &Union(&[Text, Null])),
                optional(
                    "labels",
                    &Union(&[List(&Named(&common::ToolLabel::MODEL), usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(TurnStatus, Strings(&["complete", "error", "interrupted"]));
}
