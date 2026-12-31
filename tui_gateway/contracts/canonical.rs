#[derive(serde::Deserialize)]
pub struct RuntimeDescribe {
    #[serde(default)]
    pub skin: serde_json::Value,
    pub instance_id: String,
    pub profile_id: String,
    pub authority_epoch: u64,
    pub capabilities: Vec<String>,
    pub session_create: SessionCreateDescriptor,
}
#[derive(serde::Deserialize)]
pub struct SessionCreateDescriptor {
    pub sources: Vec<String>,
    pub parameters: Vec<String>,
}
impl RuntimeDescribe {
    pub fn supports_tui(&self) -> bool {
        !self.instance_id.is_empty()
            && !self.profile_id.is_empty()
            && self.session_create.sources.iter().any(|s| s == "tui")
            && ["durable-admission-v1", "local-cli-create-v1"]
                .iter()
                .all(|c| self.capabilities.iter().any(|s| s == c))
    }
}
#[derive(serde::Serialize)]
pub struct Cancel<'a> {
    pub session_id: &'a str,
    pub admission_id: &'a str,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    use crate::contracts::events::wire as events;
    use crate::contracts::groups_bot_relay::wire as groups_bot_relay;
    wire_type!(
        A2aForwardParams,
        Object(
            &[
                required("agent", &Text),
                required("tenant", &Text),
                required("peer", &Text),
                required("context_id", &Text),
                required("input_id", &Text),
                required("text", &Text)
            ],
            false
        )
    );
    wire_type!(
        A2aForwardResult,
        Object(
            &[
                required("admission_id", &Text),
                required("ref", &Named(&CanonicalSessionRef::MODEL)),
                required("sequence", &Integer),
                required(
                    "status",
                    &Strings(&["queued", "started", "unknown", "terminal"])
                ),
                required("outcome", &Union(&[Text, Null])),
                required("authority_epoch", &Integer),
                required("execution_generation", &Union(&[Integer, Null])),
                optional(
                    "cancelled_input_ids",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional(
                    "terminal_input_ids",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                required("session_id", &Text),
                required("result", &Union(&[Any, Null]))
            ],
            false
        )
    );
    wire_type!(
        AdmissionStatus,
        Object(
            &[
                required("admission_id", &Text),
                required("ref", &Named(&CanonicalSessionRef::MODEL)),
                required("sequence", &Integer),
                required(
                    "status",
                    &Strings(&["queued", "started", "unknown", "terminal"])
                ),
                required("outcome", &Union(&[Text, Null])),
                required("authority_epoch", &Integer),
                required("execution_generation", &Union(&[Integer, Null])),
                optional(
                    "cancelled_input_ids",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional(
                    "terminal_input_ids",
                    &Union(&[List(&Text, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        CanonicalClientLabel,
        Object(
            &[
                required("name", &Text),
                optional("version", &Union(&[Text, Null])),
                optional("kind", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalGroupsPeerInviteParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("home_install_id", &Text),
                required("authority_gateway_id", &Text),
                required("authority_epoch", &Integer),
                required("member_id", &Text),
                optional("ttl_seconds", &Number),
                optional("status_ttl_seconds", &Number)
            ],
            false
        )
    );
    wire_type!(
        CanonicalGroupsPeerRegisterParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("member_id", &Text),
                optional("target_url", &Union(&[Text, Null])),
                optional("connection_id", &Union(&[Text, Null])),
                required("target_profile", &Text),
                required("grant", &Text),
                required("catalog", &Map(&Any, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        CanonicalGroupsPeerRevokeParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("grant", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalSessionInfo,
        Object(
            &[
                optional("provider", &Union(&[Text, Null])),
                optional(
                    "tools",
                    &Union(&[Map(&List(&Text, usize::MAX), usize::MAX), Null])
                ),
                optional(
                    "skills",
                    &Union(&[Map(&List(&Text, usize::MAX), usize::MAX), Null])
                ),
                optional(
                    "mcp_servers",
                    &Union(&[
                        List(&Named(&common::McpServerStatus::MODEL), usize::MAX),
                        Null
                    ])
                ),
                optional("version", &Union(&[Text, Null])),
                optional("release_date", &Union(&[Text, Null])),
                optional("update_behind", &Union(&[Any, Null])),
                optional("update_command", &Union(&[Text, Null])),
                optional("branch", &Union(&[Text, Null])),
                optional(
                    "project",
                    &Union(&[Named(&common::ProjectRef::MODEL), Null])
                ),
                optional("system_prompt", &Union(&[Text, Null])),
                optional("context_length", &Union(&[Integer, Null])),
                optional("enabled_toolsets", &Union(&[List(&Text, usize::MAX), Null])),
                optional("tool_availability", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "tool_availability_warnings",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional("unknown_toolsets", &Union(&[List(&Text, usize::MAX), Null])),
                optional("usage", &Union(&[Named(&common::Usage::MODEL), Null])),
                required("source", &Text),
                optional("model", &Union(&[Text, Null])),
                required("lazy", &Boolean),
                required("profile_id", &Text),
                required("desktop_protocol", &Text),
                required("profile_name", &Text),
                optional("cwd", &Union(&[Text, Null])),
                optional(
                    "edit_approval_policy",
                    &Union(&[Strings(&["ask", "workspace_session", "session"]), Null])
                ),
                optional("launch_request", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "client",
                    &Union(&[Named(&CanonicalClientLabel::MODEL), Null])
                ),
                optional("reasoning_effort", &Union(&[Text, Null])),
                optional("reasoning_effort_wire", &Union(&[Text, Null])),
                optional("service_tier", &Union(&[Text, Null])),
                optional("fast", &Union(&[Boolean, Null])),
                optional("title", &Union(&[Text, Null])),
                optional("archived", &Union(&[Boolean, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("last_active_at", &Union(&[Number, Null])),
                optional("turn_started_at", &Union(&[Number, Null])),
                optional("yolo", &Union(&[Boolean, Null])),
                optional("approval_mode", &Union(&[Text, Null])),
                optional("api_mode", &Union(&[Text, Null])),
                optional("tool_count", &Union(&[Integer, Null])),
                optional("credential_hint", &Union(&[Text, Null])),
                optional("config_warning", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        CanonicalSessionInfoParams,
        Object(&[required("session_id", &Text)], false)
    );
    wire_type!(
        CanonicalSessionRef,
        Object(
            &[required("profile_id", &Text), required("session_id", &Text)],
            false
        )
    );
    wire_type!(
        ClarifyRespondParams,
        Object(
            &[
                required("session_id", &Text),
                required("execution_generation", &Integer),
                required("prompt_id", &Text),
                required("answer", &Text)
            ],
            false
        )
    );
    wire_type!(
        CommandObserveParams,
        Object(
            &[
                required("session_id", &Text),
                required("name", &Text),
                optional("arg", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandObserveResult,
        Object(&[required("queued", &Boolean)], false)
    );
    wire_type!(
        CronAdmissionParams,
        Object(
            &[
                required("session_id", &Text),
                required("admission_id", &Text)
            ],
            false
        )
    );
    wire_type!(CronCancelResult, Object(&[required("ok", &Boolean)], false));
    wire_type!(
        CronRunParams,
        Object(
            &[
                required("job_id", &Text),
                required("request_id", &Text),
                required("extra_prompt", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CronStatusResult,
        Object(
            &[
                required("status", &Text),
                required("result", &Union(&[List(&Any, usize::MAX), Null])),
                optional("job_flags", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("job", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("consumes_prepared", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        CronSubmitResult,
        Object(
            &[
                required("session_id", &Text),
                required("admission_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsAttachmentDownloadParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("event_id", &Text),
                required("attachment_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsAttachmentUploadParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("upload_id", &Text),
                required("kind", &Text),
                required("name", &Text),
                required("mime", &Text),
                required("data_base64", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsDiscardParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("member_id", &Text),
                required("task_id", &Text),
                required("execution_generation", &Integer)
            ],
            false
        )
    );
    wire_type!(
        GroupsDiscardResult,
        Object(
            &[
                optional("discarded", &Boolean),
                required("task", &Named(&groups_bot_relay::RoomTaskReceipt::MODEL))
            ],
            false
        )
    );
    wire_type!(
        GroupsListAllResult,
        Object(
            &[
                required(
                    "rooms",
                    &List(&Named(&ListedProfileRoom::MODEL), usize::MAX)
                ),
                required("next_offset", &Union(&[Integer, Null])),
                optional("unread_profiles", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        InboxItem,
        Object(
            &[
                required("session_id", &Text),
                required("job_id", &Text),
                required("job_name", &Text),
                required("delivered_at", &Number),
                required("preview", &Text),
                required("unread", &Boolean),
                required("running", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        InboxListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("limit", &Integer)
            ],
            false
        )
    );
    wire_type!(
        InboxListResult,
        Object(
            &[
                required("items", &List(&Named(&InboxItem::MODEL), usize::MAX)),
                required("unread_count", &Integer)
            ],
            false
        )
    );
    wire_type!(
        InboxReadParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                optional("read", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        InboxReadResult,
        Object(
            &[required("session_id", &Text), required("unread", &Boolean)],
            false
        )
    );
    wire_type!(
        KanbanRunParams,
        Object(
            &[
                required("board", &Text),
                required("task_id", &Text),
                required("run_id", &Integer),
                required("claim_lock", &Text),
                optional("db", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        KanbanRunResult,
        Object(
            &[
                required("session_id", &Text),
                required("receipt", &Named(&AdmissionStatus::MODEL))
            ],
            false
        )
    );
    wire_type!(
        ListedProfileRoom,
        Object(
            &[
                required("room_id", &Text),
                required("name", &Text),
                required(
                    "members",
                    &List(&Named(&groups_bot_relay::RoomMember::MODEL), usize::MAX)
                ),
                required("authority_gateway_id", &Text),
                required("authority_epoch", &Integer),
                required("revision", &Integer),
                required("created_at", &Number),
                required("updated_at", &Number),
                optional("idempotent", &Boolean),
                optional("disbanded_at", &Union(&[Number, Null])),
                optional("latest_seq", &Union(&[Integer, Null])),
                optional("adopted", &Union(&[Boolean, Null])),
                optional(
                    "claim_event",
                    &Union(&[Named(&groups_bot_relay::RoomEvent::MODEL), Null])
                ),
                optional(
                    "authority_claim",
                    &Union(&[Named(&groups_bot_relay::RoomEvent::MODEL), Null])
                ),
                optional(
                    "event",
                    &Union(&[Named(&groups_bot_relay::RoomEvent::MODEL), Null])
                ),
                required("profile", &Text)
            ],
            false
        )
    );
    wire_type!(
        PluginRpcParams,
        Object(&[optional("session_id", &Union(&[Text, Null]))], true)
    );
    wire_type!(
        PromptCancelParams,
        Object(
            &[
                required("session_id", &Text),
                optional("admission_id", &Union(&[Text, Null])),
                optional("input_id", &Union(&[Text, Null])),
                optional("admission_ids", &Union(&[List(&Text, usize::MAX), Null])),
                optional("input_ids", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        PromptHistoryAddParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("text", &Text)
            ],
            false
        )
    );
    wire_type!(
        PromptHistoryAddResult,
        Object(
            &[required("ok", &Boolean), required("remembered", &Boolean)],
            false
        )
    );
    wire_type!(
        PromptHistoryListResult,
        Object(&[required("entries", &List(&Text, usize::MAX))], false)
    );
    wire_type!(
        PromptReceiptParams,
        Object(
            &[
                required("session_id", &Text),
                required("admission_id", &Text),
                optional("include_result", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        PromptReceiptResult,
        Object(
            &[
                required("admission_id", &Text),
                required("ref", &Named(&CanonicalSessionRef::MODEL)),
                required("sequence", &Integer),
                required(
                    "status",
                    &Strings(&["queued", "started", "unknown", "terminal"])
                ),
                required("outcome", &Union(&[Text, Null])),
                required("authority_epoch", &Integer),
                required("execution_generation", &Union(&[Integer, Null])),
                optional(
                    "cancelled_input_ids",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional(
                    "terminal_input_ids",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional("result", &Union(&[Any, Null])),
                optional("usage", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "steer_evidence",
                    &Union(&[
                        Strings(&["consumed", "needs_confirmation", "unknown"]),
                        Null
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        PromptRecheckDetachedHoldResult,
        Object(
            &[required(
                "status",
                &Strings(&["alive", "dead", "unverified"])
            )],
            false
        )
    );
    wire_type!(
        PromptResolveUnknownParams,
        Object(
            &[
                required("session_id", &Text),
                required("admission_id", &Text),
                required("execution_generation", &Integer)
            ],
            false
        )
    );
    wire_type!(
        PromptResponseResult,
        Object(
            &[
                required("status", &Strings(&["resolved", "already_resolved"])),
                required("prompt_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        RollbackFileHistoryParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("path", &Text),
                optional("hash", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackFileHistoryResult,
        Object(
            &[
                required("enabled", &Boolean),
                required(
                    "versions",
                    &List(&Named(&RollbackFileVersion::MODEL), usize::MAX)
                ),
                required("current_hash", &Text),
                optional("matches", &Union(&[Text, Null])),
                optional(
                    "preview",
                    &Union(&[Named(&RollbackFilePreview::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        RollbackFilePreview,
        Object(
            &[
                optional("text", &Union(&[Text, Null])),
                optional("image", &Union(&[Text, Null])),
                optional("diff", &Union(&[Text, Null])),
                optional("unavailable", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackFileRestoreParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("path", &Text),
                required("hash", &Text),
                required("current_hash", &Text)
            ],
            false
        )
    );
    wire_type!(
        RollbackFileRestoreResult,
        Object(
            &[
                required("ok", &Boolean),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackFileVersion,
        Object(
            &[
                required("hash", &Text),
                required("timestamp", &Number),
                required("reason", &Text)
            ],
            false
        )
    );
    wire_type!(
        RollbackSessionDiffParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackSessionDiffResult,
        Object(
            &[
                required("enabled", &Boolean),
                optional("success", &Boolean),
                optional("stat", &Text),
                optional("diff", &Text),
                optional("diff_lines", &Integer),
                optional("empty", &Boolean),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RoomAttachment,
        Object(
            &[
                required("attachment_id", &Text),
                required("kind", &Text),
                required("name", &Text),
                required("size", &Integer),
                required("mime", &Text),
                required("sha256", &Text),
                required("state", &Text),
                required("created_at", &Number),
                required("idempotent", &Boolean),
                optional("event_id", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        RoomAttachmentBytes,
        Object(
            &[
                required("attachment_id", &Text),
                required("kind", &Text),
                required("name", &Text),
                required("size", &Integer),
                required("mime", &Text),
                required("sha256", &Text),
                required("state", &Text),
                required("created_at", &Number),
                required("idempotent", &Boolean),
                optional("event_id", &Union(&[Text, Null])),
                required("data_base64", &Text)
            ],
            true
        )
    );
    wire_type!(RuntimeDescribeParams, Object(&[], false));
    wire_type!(
        RuntimeDescribeResult,
        Object(
            &[
                required("instance_id", &Text),
                required("profile_id", &Text),
                required("authority_epoch", &Integer),
                required("capabilities", &List(&Text, usize::MAX)),
                required("session_create", &Named(&SessionCreateDescriptor::MODEL)),
                optional("skin", &Union(&[Named(&events::SkinPayload::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionAccountUsage,
        Object(&[required("lines", &List(&Text, usize::MAX))], false)
    );
    wire_type!(
        SessionAccountUsageParams,
        Object(&[required("session_id", &Text)], false)
    );
    wire_type!(
        SessionAutomationParams,
        Object(
            &[
                required("session_id", &Text),
                required("kind", &Strings(&["goal", "loop", "heartbeat"])),
                required("call", &Text),
                optional("args", &Union(&[List(&Any, usize::MAX), Null])),
                optional("kwargs", &Union(&[Map(&Any, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionAutomationResult,
        Object(
            &[
                required("state", &Union(&[Text, Null])),
                optional("value", &Union(&[Any, Null])),
                optional("error", &Union(&[Map(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionCreateDescriptor,
        Object(
            &[
                required("sources", &List(&Text, usize::MAX)),
                required("parameters", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        SessionDetachParams,
        Object(
            &[
                required("session_id", &Text),
                required("subscription_id", &Text),
                optional("end_reason", &Union(&[Text, Null])),
                optional("reset_to_session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionDetachResult,
        Object(
            &[
                required("session_id", &Text),
                required("subscription_id", &Text),
                required("detached", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        SessionExportParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("format", &Text),
                optional("redact", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        SessionExportResult,
        Object(
            &[
                required("format", &Text),
                required("filename", &Text),
                required("content", &Text)
            ],
            false
        )
    );
    wire_type!(
        SessionMutateParams,
        Object(
            &[
                required("session_id", &Text),
                required("request_id", &Text),
                required("expected_revision", &Integer),
                required("operation", &Text),
                required("payload", &Map(&Any, usize::MAX)),
                optional("expected_generation", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionMutateResult,
        Object(
            &[
                required("session_id", &Text),
                required("operation", &Text),
                optional("revision", &Union(&[Integer, Null]))
            ],
            true
        )
    );
    wire_type!(
        SessionPruneParams,
        Object(
            &[
                optional("filters", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("never_active_days", &Union(&[Number, Null])),
                optional("ids", &Union(&[List(&Text, usize::MAX), Null])),
                optional("empty", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionPruneResult,
        Object(
            &[
                required("deleted", &Integer),
                optional("routing_deleted", &Union(&[Integer, Null])),
                optional("skipped", &Union(&[Integer, Null])),
                optional("skipped_ids", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionStats,
        Object(
            &[
                required("input_tokens", &Integer),
                required("output_tokens", &Integer),
                required("cache_read_tokens", &Integer),
                required("cache_write_tokens", &Integer),
                required("prompt_tokens", &Integer),
                required("completion_tokens", &Integer),
                required("total_tokens", &Integer),
                required("reasoning_tokens", &Integer),
                required("api_calls", &Integer),
                required("last_prompt_tokens", &Integer),
                required("context_tokens", &Integer),
                optional("context_length", &Union(&[Integer, Null])),
                optional("config_context_length", &Union(&[Integer, Null])),
                optional("context_source", &Union(&[Text, Null])),
                required("compression_count", &Integer),
                optional("avg_latency_s", &Union(&[Number, Null])),
                optional("tokens_per_s", &Union(&[Number, Null])),
                required("last_turn_tokens", &Integer),
                optional("rate_limit", &Union(&[Map(&Any, usize::MAX), Null])),
                required("active_subagents", &Integer),
                required("model", &Text),
                required("provider", &Text),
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
        SessionStatsParams,
        Object(&[required("session_id", &Text)], false)
    );
    wire_type!(
        WorkerAdoption,
        Object(
            &[
                required("execution_id", &Text),
                required("session_id", &Text),
                required("kind", &Text),
                required("owner_epoch", &Integer),
                required("generation", &Integer),
                required("status", &Text),
                required("last_sequence", &Integer),
                required("dispatch_receipts", &Boolean),
                optional("publish_excluded_tail_ids", &Boolean),
                optional("compaction_prompt", &Boolean),
                optional("turn_clock", &Boolean)
            ],
            true
        )
    );
    wire_type!(
        WorkerExecution,
        Object(
            &[
                required("execution_id", &Text),
                required("session_id", &Text),
                required("kind", &Text),
                required("owner_epoch", &Integer),
                required("generation", &Integer),
                required("status", &Text),
                required("last_sequence", &Integer)
            ],
            true
        )
    );
    wire_type!(
        WorkerPersistParams,
        Object(
            &[
                required("profile_id", &Text),
                required("session_id", &Text),
                required("execution_id", &Text),
                required("generation", &Integer),
                required("pid", &Integer),
                required("birth", &Number),
                required("secret", &Text),
                required("epoch", &Integer),
                required("sequence", &Integer),
                required("operation", &Text),
                required("payload", &Map(&Any, usize::MAX))
            ],
            false
        )
    );
    wire_type!(WorkerPersistResult, Object(&[], true));
    wire_type!(
        WorkerRegisterParams,
        Object(
            &[
                required("profile_id", &Text),
                required("session_id", &Text),
                required("execution_id", &Text),
                required("generation", &Integer),
                required("pid", &Integer),
                required("birth", &Number),
                required("secret", &Text),
                required("kind", &Text)
            ],
            false
        )
    );
    wire_type!(
        WorkerScopeParams,
        Object(
            &[
                required("profile_id", &Text),
                required("session_id", &Text),
                required("execution_id", &Text),
                required("generation", &Integer),
                required("pid", &Integer),
                required("birth", &Number),
                required("secret", &Text)
            ],
            false
        )
    );
}
