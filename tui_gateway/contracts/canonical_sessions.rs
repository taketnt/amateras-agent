#[derive(serde::Serialize)]
pub struct Create<'a> {
    pub request_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<&'a str>,
    pub source: Source,
}
#[derive(serde::Serialize)]
pub struct Submit<'a> {
    pub session_id: &'a str,
    pub text: &'a str,
    pub submission_id: &'a str,
}
#[derive(serde::Deserialize)]
pub struct Snapshot {
    pub session_id: String,
    pub running: bool,
    pub last_sequence: u64,
    #[serde(default)]
    pub open_requests: Vec<super::sessions::OpenRequest>,
}
#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Tui,
    Cli,
}
#[derive(serde::Serialize)]
pub struct Approval<'a> {
    pub session_id: &'a str,
    pub execution_generation: u64,
    pub prompt_id: &'a str,
    pub choice: super::server_requests::ApprovalChoice,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include: Option<&'a [u32]>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::canonical::wire as canonical;
    use crate::contracts::common::wire as common;
    use crate::contracts::connectors_operation::wire as connectors_operation;
    use crate::contracts::sessions::wire as sessions;
    wire_type!(
        CanonicalApprovalParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                required("execution_generation", &Integer),
                required("prompt_id", &Text),
                required("choice", &Text),
                optional("include", &Union(&[List(&Integer, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalAttachment,
        Object(&[required("path", &Text), required("mime", &Text)], false)
    );
    wire_type!(
        CanonicalCorrectionAck,
        Object(
            &[
                required("status", &Strings(&["queued", "redirected", "rejected"])),
                required("text", &Text),
                required("execution_generation", &Integer),
                required("authority_epoch", &Integer),
                optional("delivered", &Union(&[LiteralBool(false), Null])),
                optional("submission_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalCorrectionParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                required("execution_generation", &Integer),
                required("text", &Text),
                optional(
                    "attachments",
                    &Union(&[List(&Named(&CanonicalAttachment::MODEL), usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        CanonicalCorrectionResult,
        Union(&[
            Named(&CanonicalCorrectionAck::MODEL),
            Named(&CanonicalVoiceStopped::MODEL)
        ])
    );
    wire_type!(
        CanonicalCreateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("request_id", &Union(&[Text, Null])),
                optional(
                    "source",
                    &Strings(&["cli", "tui", "gui", "acp", "tool", "oneshot"])
                ),
                optional("cwd", &Union(&[Text, Null])),
                optional("row_cwd", &Union(&[Text, Null])),
                optional("project_id", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional("base_url", &Union(&[Text, Null])),
                optional("api_key", &Union(&[Text, Null])),
                optional("toolsets", &Union(&[List(&Text, usize::MAX), Null])),
                optional("reasoning", &Union(&[Text, Null])),
                optional("max_turns", &Union(&[Integer, Text, Null])),
                optional("ignore_rules", &Boolean),
                optional("yolo", &Boolean),
                optional("safe_mode", &Boolean),
                optional("ignore_user_config", &Boolean),
                optional("skills", &Union(&[List(&Text, usize::MAX), Null])),
                optional("checkpoints", &Boolean),
                optional("accept_hooks", &Boolean),
                optional("pass_session_id", &Boolean),
                optional("editor", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("title", &Union(&[Text, Null])),
                optional("hidden", &Boolean),
                optional("follow_profile_config", &Union(&[Boolean, Null])),
                optional("service_tier", &Union(&[Text, Null])),
                optional("cwd_explicit", &Union(&[Boolean, Null])),
                optional("run_budget", &Union(&[Number, Null])),
                optional("verbose", &Boolean),
                optional("client_env", &Union(&[Map(&Text, usize::MAX), Null])),
                optional(
                    "client",
                    &Union(&[Named(&common::CanonicalClientIdentity::MODEL), Null])
                ),
                optional("cols", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalDetachedHold,
        Object(
            &[
                required("first_detected_at", &Number),
                required("check_deadline_at", &Number),
                required("remaining_s", &Number)
            ],
            false
        )
    );
    wire_type!(
        CanonicalEventsParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                optional("last_sequence", &Integer),
                optional("last_seen", &Integer),
                optional("replay_epoch", &Union(&[Text, Null])),
                optional("max_bytes", &Union(&[NonNegativeInteger, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalEventsResult,
        Object(
            &[
                required(
                    "events",
                    &List(&Named(&CanonicalReplayEvent::MODEL), usize::MAX)
                ),
                required("latest_seq", &Integer),
                required("last_sequence", &Integer),
                required("epoch", &Text),
                required("replay_epoch", &Text),
                required("truncated", &Boolean),
                required("snapshot_required", &Boolean),
                required("count", &Integer),
                optional("more", &Union(&[Boolean, Null])),
                optional(
                    "open_requests",
                    &Union(&[
                        List(&Named(&sessions::OpenRequestEntry::MODEL), usize::MAX),
                        Null
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        CanonicalInterruptParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                required("execution_generation", &Integer),
                optional("hold_queue", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalInterruptResult,
        Object(
            &[
                required("ref", &Named(&canonical::CanonicalSessionRef::MODEL)),
                required("instance_id", &Text),
                required("authority_epoch", &Integer),
                required("revision", &Integer),
                required("execution_generation", &Integer),
                required(
                    "execution_state",
                    &Strings(&["idle", "running", "waiting", "unknown", "terminal"])
                ),
                optional("hold_stored", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("scope", &Strings(&["live", "stored"])),
                optional("limit", &Integer),
                optional("title", &Union(&[Text, Null])),
                optional("include_hidden", &Boolean),
                optional("workspace", &Union(&[Text, Null])),
                optional("picker", &Boolean),
                optional("query", &Union(&[Text, Null])),
                optional("cursor", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalListResult,
        Object(
            &[
                required(
                    "sessions",
                    &List(&Named(&CanonicalSessionListRow::MODEL), usize::MAX)
                ),
                required("scope", &Strings(&["stored", "live"])),
                optional("next_cursor", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalModelOverride,
        Object(
            &[
                required("model", &Text),
                optional("provider", &Union(&[Text, Null])),
                optional("reasoning", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalPendingAdmission,
        Object(
            &[
                required("admission_id", &Text),
                required("ref", &Named(&canonical::CanonicalSessionRef::MODEL)),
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
                optional(
                    "detached_hold",
                    &Union(&[Named(&CanonicalDetachedHold::MODEL), Null])
                ),
                required("input_id", &Text),
                required("text", &Text),
                optional(
                    "controls",
                    &Union(&[
                        List(&Strings(&["steer", "replace", "send_next"]), usize::MAX),
                        Null
                    ])
                ),
                optional("steering", &Union(&[Boolean, Null])),
                optional(
                    "client",
                    &Union(&[Named(&canonical::CanonicalClientLabel::MODEL), Null])
                ),
                optional("automation", &Union(&[Boolean, Null])),
                optional("display_kind", &Union(&[Strings(&["hidden"]), Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalPendingPrompt,
        Object(
            &[
                required("kind", &Strings(&["approval", "clarify"])),
                required("prompt_id", &Text),
                required("execution_generation", &Integer),
                required("choices", &List(&Text, usize::MAX)),
                optional("command", &Union(&[Text, Null])),
                optional("description", &Union(&[Text, Null])),
                optional(
                    "approval_kind",
                    &Union(&[
                        Strings(&["command", "access", "network", "schedule", "schedule_edit"]),
                        Null
                    ])
                ),
                optional("optional", &Union(&[Boolean, Null])),
                optional("edit", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "jobs",
                    &Union(&[List(&Named(&common::ApprovalJob::MODEL), usize::MAX), Null])
                ),
                optional("question", &Union(&[Text, Null])),
                optional("multi_select", &Union(&[Boolean, Null])),
                optional("timeout_s", &Union(&[Integer, Null])),
                optional("created_at", &Union(&[Number, Null])),
                optional("deadline_at", &Union(&[Number, Null])),
                optional("remaining_s", &Union(&[Number, Null])),
                optional("restored", &Union(&[Boolean, Null])),
                optional("why", &Union(&[Text, Null])),
                optional("effect", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "file_diff",
                    &Union(&[Named(&common::ApprovalFileDiff::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        CanonicalReplaceQueuedParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                required("admission_id", &Text),
                required("submission_id", &Text),
                required("text", &Text),
                optional(
                    "surface",
                    &Union(&[Strings(&["desktop", "tui", "cli"]), Null])
                ),
                optional(
                    "attachments",
                    &Union(&[List(&Named(&CanonicalAttachment::MODEL), usize::MAX), Null])
                ),
                optional("display_kind", &Union(&[Strings(&["hidden"]), Null])),
                optional("title_preview", &Union(&[Text, Null])),
                optional("reply_to", &Union(&[Map(&Any, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalReplayEvent,
        Object(
            &[
                required("type", &Text),
                required("session_id", &Text),
                required("payload", &Map(&Any, usize::MAX)),
                required("replay_epoch", &Text),
                required("seq", &Integer),
                optional("authority_epoch", &Union(&[Integer, Null])),
                optional("execution_generation", &Union(&[Integer, Null])),
                optional("admission_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalResumeParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("session_id", &Text),
                optional("title", &Union(&[Text, Null])),
                optional("latest", &Union(&[Strings(&["cli", "tui"]), Null])),
                optional("workspace", &Union(&[Text, Null])),
                optional("source", &Union(&[Text, Null])),
                optional("editor", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("api_key", &Union(&[Text, Null])),
                optional("defer_history", &Boolean),
                optional("omit_messages", &Boolean),
                optional("cols", &Union(&[Integer, Null])),
                optional("display_projection", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        CanonicalSessionHandle,
        Object(
            &[
                required("ref", &Named(&canonical::CanonicalSessionRef::MODEL)),
                required("instance_id", &Text),
                required("authority_epoch", &Integer),
                required("revision", &Integer),
                required("execution_generation", &Integer),
                required(
                    "execution_state",
                    &Strings(&["idle", "running", "waiting", "unknown", "terminal"])
                )
            ],
            false
        )
    );
    wire_type!(
        CanonicalSessionListRow,
        Object(
            &[
                required("session_id", &Text),
                required("id", &Text),
                required("title", &Text),
                required("source", &Union(&[Text, Null])),
                required("started_at", &Union(&[Number, Null])),
                required("message_count", &Integer),
                required("running", &Boolean),
                optional("model", &Union(&[Text, Null])),
                optional("resolved_id", &Union(&[Text, Null])),
                optional("root_title", &Union(&[Text, Null])),
                optional("preview", &Union(&[Text, Null])),
                optional("last_reply", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("git_branch", &Union(&[Text, Null])),
                optional("workspace", &Union(&[Text, Null])),
                optional("last_active_at", &Union(&[Number, Null])),
                optional("pinned", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalSessionParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalSnapshot,
        Object(
            &[
                required("session_id", &Text),
                required("stored_session_id", &Text),
                required(
                    "messages",
                    &List(&Named(&common::TranscriptMessage::MODEL), usize::MAX)
                ),
                optional("messages_omitted", &Union(&[Boolean, Null])),
                optional(
                    "display_messages",
                    &Union(&[
                        List(&Named(&common::TranscriptMessage::MODEL), usize::MAX),
                        Null
                    ])
                ),
                required("message_count", &Integer),
                required("running", &Boolean),
                optional("turn_started_at", &Union(&[Number, Null])),
                required("authority_epoch", &Integer),
                required("replay_epoch", &Text),
                required("last_sequence", &Integer),
                required("subscription_id", &Text),
                required("revision", &Integer),
                required("execution_generation", &Integer),
                required(
                    "pending",
                    &List(&Named(&CanonicalPendingAdmission::MODEL), usize::MAX)
                ),
                optional("queue_held", &Union(&[Boolean, Null])),
                required(
                    "prompts",
                    &List(&Named(&CanonicalPendingPrompt::MODEL), usize::MAX)
                ),
                required("info", &Named(&CanonicalSnapshotInfo::MODEL)),
                optional(
                    "pending_connection",
                    &Union(&[
                        Named(&connectors_operation::ConnectionRequestPayload::MODEL),
                        Null
                    ])
                ),
                optional(
                    "todo_state",
                    &Union(&[Named(&sessions::TodoState::MODEL), Null])
                ),
                optional(
                    "open_requests",
                    &Union(&[
                        List(&Named(&sessions::OpenRequestEntry::MODEL), usize::MAX),
                        Null
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        CanonicalSnapshotInfo,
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
                required("desktop_protocol", &Strings(&["hermes-gateway-v1"])),
                optional("source", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("lazy", &Union(&[Boolean, Null])),
                optional("profile_id", &Union(&[Text, Null])),
                optional("profile_name", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("terminal_backend", &Union(&[Text, Null])),
                optional(
                    "edit_approval_policy",
                    &Union(&[Strings(&["ask", "workspace_session", "session"]), Null])
                ),
                optional("launch_request", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "client",
                    &Union(&[Named(&canonical::CanonicalClientLabel::MODEL), Null])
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
            false
        )
    );
    wire_type!(
        CanonicalSteerQueuedParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                required("admission_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalSubmitParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                required("text", &Text),
                optional("submission_id", &Union(&[Text, Null])),
                optional("input_id", &Union(&[Text, Null])),
                optional("queued", &Boolean),
                optional("interrupt_admission_id", &Union(&[Text, Null])),
                optional(
                    "attachments",
                    &Union(&[List(&Named(&CanonicalAttachment::MODEL), usize::MAX), Null])
                ),
                optional("finite", &Boolean),
                optional("unattended", &Boolean),
                optional("hermes_launched", &Boolean),
                optional("surface", &Union(&[Text, Null])),
                optional("interrupted", &Boolean),
                optional("display_kind", &Union(&[Strings(&["hidden"]), Null])),
                optional("title_preview", &Union(&[Text, Null])),
                optional("reply_to", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "turn_author",
                    &Union(&[Named(&CanonicalTurnAuthor::MODEL), Null])
                ),
                optional("api_text", &Union(&[Text, Null])),
                optional("goal_resume", &Union(&[Text, Null])),
                optional(
                    "model_override",
                    &Union(&[Named(&CanonicalModelOverride::MODEL), Null])
                ),
                optional("clarify_batch", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        CanonicalSubmitResult,
        Union(&[
            Named(&canonical::AdmissionStatus::MODEL),
            Named(&CanonicalVoiceStopped::MODEL)
        ])
    );
    wire_type!(
        CanonicalTurnAuthor,
        Object(
            &[
                optional("id", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("is_bot", &Boolean),
                optional("origin", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalVoiceStopped,
        Object(&[required("voice_stopped", &LiteralBool(true))], false)
    );
    wire_type!(
        SessionWorktree,
        Object(
            &[
                required("path", &Text),
                optional("branch", &Union(&[Text, Null])),
                required("repo", &Text),
                optional("subagent_id", &Union(&[Text, Null])),
                optional("goal", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionWorktreesResult,
        Object(
            &[optional(
                "worktrees",
                &List(&Named(&SessionWorktree::MODEL), usize::MAX)
            )],
            false
        )
    );
}

#[test]
fn create_omits_unspecified_directory() {
    let request = |cwd| {
        serde_json::to_value(Create {
            request_id: "r",
            source: Source::Tui,
            cwd,
        })
        .unwrap()
    };
    assert_eq!(
        request(None),
        serde_json::json!({"request_id":"r","source":"tui"})
    );
    assert_eq!(request(Some("/作業 dir"))["cwd"], "/作業 dir");
}
