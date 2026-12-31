#[derive(serde::Serialize)]
pub struct SessionParams<'a> {
    pub session_id: &'a str,
}

// Wire definitions for the supported gateway operations.
pub mod wire {

    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    wire_type!(
        AccountOwner,
        Object(&[required("type", &Strings(&["account"]))], false)
    );
    wire_type!(
        ApprovalBoundary,
        Object(
            &[
                required("host", &Strings(&["tool_host", "device"])),
                required(
                    "availability",
                    &Strings(&["verified", "configured", "unavailable", "unknown"])
                ),
                required("mounts", &Named(&ApprovalBoundaryMounts::MODEL)),
                required("network", &Named(&ApprovalBoundaryNetwork::MODEL))
            ],
            true
        )
    );
    wire_type!(
        ApprovalBoundaryMounts,
        Object(
            &[
                required("scope", &Strings(&["host", "device", "listed", "unknown"])),
                required("source", &Strings(&["verified", "configured", "unknown"])),
                optional("paths", &Union(&[List(&Text, usize::MAX), Null])),
                optional("host_access", &Union(&[Boolean, Null]))
            ],
            true
        )
    );
    wire_type!(
        ApprovalBoundaryNetwork,
        Object(
            &[
                required(
                    "policy",
                    &Strings(&["unrestricted", "on", "off", "unknown"])
                ),
                required("source", &Strings(&["verified", "configured", "unknown"]))
            ],
            true
        )
    );
    wire_type!(
        ApprovalFileDiff,
        Object(
            &[
                required("path", &Text),
                required("diff", &Text),
                optional("partial", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ApprovalJob,
        Object(
            &[
                required("index", &Integer),
                optional("name", &Text),
                optional("summary", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalClientIdentity,
        Object(
            &[
                required("name", &Text),
                optional("version", &Union(&[Text, Null])),
                optional("kind", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(EmptyResult, Object(&[], false));
    wire_type!(
        McpServerStatus,
        Object(
            &[
                optional("name", &Text),
                optional("status", &Union(&[Text, Null])),
                optional("tool_count", &Union(&[Integer, Null])),
                optional("error", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        MessageReaction,
        Object(
            &[
                required("emoji", &Text),
                required("author", &Text),
                optional("at", &Union(&[Number, Null])),
                optional("seen", &Union(&[Boolean, Null]))
            ],
            true
        )
    );
    wire_type!(OkResult, Object(&[optional("ok", &Boolean)], false));
    wire_type!(
        PendingApproval,
        Object(
            &[
                optional("request_id", &Union(&[Text, Null])),
                optional("command", &Union(&[Text, Null])),
                optional("description", &Union(&[Text, Null])),
                optional("pattern_key", &Union(&[Text, Null])),
                optional("pattern_keys", &Union(&[List(&Text, usize::MAX), Null])),
                optional("allow_permanent", &Union(&[Boolean, Null])),
                optional("allow_session", &Union(&[Boolean, Null])),
                optional("smart_denied", &Union(&[Boolean, Null])),
                optional("choices", &Union(&[List(&Text, usize::MAX), Null])),
                optional("tool_name", &Union(&[Text, Null])),
                optional("kind", &Union(&[Text, Null])),
                optional(
                    "jobs",
                    &Union(&[List(&Named(&ApprovalJob::MODEL), usize::MAX), Null])
                ),
                optional("runs_on", &Union(&[Text, Null])),
                optional("boundary", &Union(&[Named(&ApprovalBoundary::MODEL), Null])),
                optional("why", &Union(&[Text, Null])),
                optional(
                    "file_diff",
                    &Union(&[Named(&ApprovalFileDiff::MODEL), Null])
                ),
                optional(
                    "rule_proposal",
                    &Union(&[Named(&RuleProposal::MODEL), Null])
                )
            ],
            true
        )
    );
    wire_type!(
        ProfileParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        ProjectRef,
        Object(
            &[
                required("id", &Text),
                required("slug", &Text),
                required("name", &Text),
                optional("primary_path", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        PromptCacheMiss,
        Object(
            &[
                required("scope", &Text),
                required("observed", &Text),
                required("requests", &Integer),
                required("expected", &Integer),
                required("surprises", &Integer),
                required("recached_tokens", &Integer),
                optional("written_tokens", &Integer),
                optional("writes_unknown", &Integer),
                optional(
                    "last",
                    &Union(&[Named(&PromptCacheMissReport::MODEL), Null])
                ),
                optional(
                    "children",
                    &Union(&[Named(&PromptCacheMissChildren::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        PromptCacheMissChildren,
        Object(
            &[
                required("expected", &Integer),
                required("surprises", &Integer),
                required("written_tokens", &Integer),
                optional(
                    "last",
                    &Union(&[Named(&PromptCacheMissReport::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        PromptCacheMissReport,
        Object(
            &[
                required("at", &Number),
                required("kind", &Text),
                required("cause", &Text),
                required("confidence", &Text),
                required("read_tokens", &Integer),
                optional("write_tokens", &Union(&[Integer, Null])),
                required("prompt_tokens", &Integer),
                required("diverged_at", &Text)
            ],
            false
        )
    );
    wire_type!(
        RuleProposal,
        Object(
            &[
                required("kind", &Strings(&["command_patterns"])),
                required("scope", &Strings(&["profile"])),
                required("pattern_keys", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        SessionLiveInfo,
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
                optional("project", &Union(&[Named(&ProjectRef::MODEL), Null])),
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
                optional("usage", &Union(&[Named(&Usage::MODEL), Null])),
                optional("profile_name", &Union(&[Text, Null])),
                optional(
                    "mcp_servers",
                    &List(&Named(&McpServerStatus::MODEL), usize::MAX)
                ),
                optional("system_prompt", &Union(&[Text, Null])),
                optional("credential_warning", &Union(&[Text, Null])),
                optional("lazy", &Union(&[Boolean, Null]))
            ],
            true
        )
    );
    wire_type!(
        SessionOwner,
        Object(
            &[
                required("type", &Strings(&["session"])),
                required("session_id", &BoundedText(1, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        SessionParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SubagentStatus,
        Strings(&[
            "queued",
            "running",
            "completed",
            "failed",
            "error",
            "timeout",
            "interrupted"
        ])
    );
    wire_type!(
        ToolLabel,
        Object(
            &[
                required("kind", &Named(&ToolLabelKind::MODEL)),
                required("app", &Text),
                required("action", &Text),
                required("emoji", &Text),
                required("text", &Text),
                required("name", &Text),
                optional("preview", &Text)
            ],
            false
        )
    );
    wire_type!(ToolLabelKind, Strings(&["connector", "mcp", "tool"]));
    wire_type!(
        TranscriptMessage,
        Object(
            &[
                required("role", &Text),
                optional("text", &Union(&[Text, Null])),
                optional("content", &Union(&[Any, Null])),
                optional("tool_call_id", &Union(&[Text, Null])),
                optional("timestamp", &Union(&[Number, Null])),
                optional("row_id", &Union(&[Integer, Null])),
                optional("display_kind", &Union(&[Text, Null])),
                optional("display_metadata", &Union(&[Any, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("context", &Union(&[Text, Null])),
                optional("args", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "labels",
                    &Union(&[List(&Named(&ToolLabel::MODEL), usize::MAX), Null])
                ),
                optional("reasoning", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        UndoRollbackHint,
        Object(
            &[
                optional("files", &List(&Text, usize::MAX)),
                required("text", &Text)
            ],
            false
        )
    );
    wire_type!(
        Usage,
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
                    &Union(&[Named(&PromptCacheMiss::MODEL), Null])
                )
            ],
            true
        )
    );
}
