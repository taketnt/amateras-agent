#[derive(serde::Deserialize)]
pub struct ProfileCanonicalSession {
    pub id: String,
    pub resolved_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub message_count: u64,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    wire_type!(
        CompletePathParams,
        Object(
            &[
                optional("word", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CompletionItemsResult,
        Object(
            &[optional(
                "items",
                &List(&Named(&CompletionItem::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        CompleteSlashParams,
        Object(
            &[
                optional("text", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CompletionItem,
        Object(
            &[
                required("text", &Text),
                optional("display", &Text),
                optional("meta", &Text),
                optional("kind", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CompleteSlashResult,
        Object(
            &[
                optional("items", &List(&Named(&CompletionItem::MODEL), usize::MAX)),
                optional("replace_from", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    use crate::contracts::config_free_tier_control::wire as config_free_tier_control;
    wire_type!(
        CapabilityEntry,
        Object(
            &[required("name", &Text), optional("enabled", &Boolean)],
            false
        )
    );
    wire_type!(
        DelegationOutcome,
        Object(
            &[
                required("delegation_id", &Text),
                required("task_index", &Integer),
                required("status", &Text)
            ],
            false
        )
    );
    wire_type!(
        FailedDelegation,
        Object(
            &[
                required("delegation_id", &Text),
                optional("task_index", &Integer),
                required("status", &Text),
                optional("goal", &Text),
                optional("error", &Union(&[Text, Null])),
                optional("dispatched_at", &Union(&[Number, Null])),
                optional("completed_at", &Union(&[Number, Null]))
            ],
            false
        )
    );
    wire_type!(
        ForeignSessionRow,
        Object(
            &[
                required("id", &Text),
                required("source", &Named(&ForeignSource::MODEL)),
                required("label", &Text),
                optional("title", &Text),
                optional("cwd", &Union(&[Text, Null])),
                required("mtime", &Number),
                optional("turn_count", &Integer),
                optional("excerpt", &Text)
            ],
            false
        )
    );
    wire_type!(ForeignSource, Strings(&["claude", "codex"]));
    wire_type!(
        ForeignTurn,
        Object(
            &[required("role", &Text), required("content", &Text)],
            false
        )
    );
    wire_type!(
        McpServerEntry,
        Object(
            &[
                required("name", &Text),
                optional("enabled", &Boolean),
                optional("transport", &Text)
            ],
            false
        )
    );
    wire_type!(
        ModelDisconnectParams,
        Object(
            &[
                required("slug", &Text),
                optional("session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ModelDisconnectResult,
        Object(
            &[
                required("slug", &Text),
                required("name", &Text),
                required("disconnected", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ModelSaveKeyParams,
        Object(
            &[
                required("slug", &Text),
                required("api_key", &Text),
                optional("session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ModelSaveKeyResult,
        Object(
            &[required(
                "provider",
                &Named(&config_free_tier_control::ModelOptionProvider::MODEL)
            )],
            false
        )
    );
    wire_type!(
        PasteCollapseParams,
        Object(&[optional("text", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        PasteCollapseResult,
        Object(
            &[
                required("placeholder", &Text),
                required("path", &Text),
                required("lines", &Integer)
            ],
            false
        )
    );
    wire_type!(
        ProfileCanonicalSession,
        Object(
            &[
                required("id", &Text),
                required("resolved_id", &Text),
                optional("root_title", &Text),
                optional("title", &Text),
                optional("preview", &Text),
                optional("started_at", &Union(&[Number, Integer])),
                optional("last_active", &Union(&[Number, Integer])),
                optional("message_count", &Integer),
                optional("live_message_count", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfileCreateReceipt,
        Object(
            &[
                required("path", &Text),
                required("display_path", &Text),
                required("launch_label", &Text),
                required("source_label", &Text),
                required("skills_synced", &Union(&[Integer, Null])),
                required("skills_opted_out", &Boolean),
                required("alias_path", &Union(&[Text, Null])),
                required("alias_collision", &Union(&[Text, Null])),
                required(
                    "mirrored",
                    &Map(&Union(&[Boolean, Strings(&["shared"])]), usize::MAX)
                ),
                required("warnings", &List(&Text, usize::MAX)),
                required("cloned_plugins", &List(&Text, usize::MAX)),
                required("memory_provider", &Union(&[Text, Null])),
                required("channels_left_behind", &List(&Text, usize::MAX)),
                required("shared_channels", &List(&Text, usize::MAX)),
                required("served_now", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfileMirrored,
        Object(
            &[
                optional("env", &Boolean),
                optional("auth", &Union(&[Boolean, Strings(&["shared"])])),
                optional("model_inherited", &Boolean),
                optional("voice", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ProfileModelPin,
        Object(
            &[optional("provider", &Text), optional("default", &Text)],
            false
        )
    );
    wire_type!(
        ProfileNameParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfileRow,
        Object(
            &[
                required("name", &Text),
                required("path", &Text),
                optional("is_default", &Boolean),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional("description", &Text),
                optional("display_name", &Text),
                optional("display_name_from_machine", &Boolean),
                optional("skill_count", &Integer),
                optional("previous_names", &List(&Text, usize::MAX)),
                optional(
                    "last_session",
                    &Union(&[Named(&ProfileSessionPreview::MODEL), Null])
                ),
                optional(
                    "worker_session",
                    &Union(&[Named(&ProfileWorkerSession::MODEL), Null])
                ),
                optional(
                    "canonical_session",
                    &Union(&[Named(&ProfileCanonicalSession::MODEL), Null])
                ),
                optional("ui_meta_revisions", &Map(&Integer, usize::MAX)),
                optional("ui_meta", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("has_avatar", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ProfileSessionPreview,
        Object(
            &[
                required("id", &Text),
                optional("title", &Text),
                optional("preview", &Text),
                optional("started_at", &Union(&[Number, Integer])),
                optional("last_active", &Union(&[Number, Integer])),
                optional("message_count", &Integer),
                optional("live_message_count", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfileWorkerSession,
        Object(
            &[
                required("id", &Text),
                optional("source", &Text),
                optional("title", &Text),
                optional("last_active", &Union(&[Number, Integer]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesConfigureApplied,
        Object(
            &[
                optional("ui_meta", &Union(&[Boolean, Null])),
                optional(
                    "ui_meta_revisions",
                    &Union(&[Map(&Integer, usize::MAX), Null])
                ),
                optional(
                    "ui_meta_conflicts",
                    &Union(&[Map(&Named(&UiMetaConflict::MODEL), usize::MAX), Null])
                ),
                optional("soul", &Union(&[Boolean, Null])),
                optional("description", &Union(&[Boolean, Null])),
                optional("model", &Union(&[Boolean, Null])),
                optional("skills", &Union(&[Boolean, Null])),
                optional("toolsets", &Union(&[Boolean, Null])),
                optional("mcp_servers", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesConfigureParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("ui_meta", &Union(&[Map(&Any, usize::MAX), Null])),
                optional(
                    "ui_meta_expected_revisions",
                    &Union(&[Map(&Integer, usize::MAX), Null])
                ),
                optional("soul", &Union(&[Text, Null])),
                optional("description", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional("confirm_expensive_model", &Union(&[Boolean, Text, Null])),
                optional("disabled_skills", &Union(&[List(&Text, usize::MAX), Null])),
                optional("enabled_toolsets", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "enabled_mcp_servers",
                    &Union(&[List(&Text, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ProfilesConfigureResult,
        Object(
            &[
                required("ok", &Boolean),
                required("applied", &Named(&ProfilesConfigureApplied::MODEL)),
                optional("confirm_required", &Union(&[Boolean, Null])),
                optional("confirm_message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesCreateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                optional("description", &Union(&[Text, Null])),
                optional("clone_from", &Union(&[Text, Null])),
                optional("clone_all", &Union(&[Boolean, Text, Null])),
                optional("clone_channels", &Union(&[Boolean, Text, Null])),
                optional("no_skills", &Union(&[Boolean, Text, Null])),
                optional("no_alias", &Union(&[Boolean, Text, Null])),
                optional("soul", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional("share_auth", &Union(&[Boolean, Text, Null])),
                optional("mirror_credentials", &Union(&[Boolean, Text, Null])),
                optional("clone_config", &Union(&[Boolean, Text, Null])),
                optional("sync_imports", &Union(&[Boolean, Text, Null])),
                optional("report", &Union(&[Boolean, Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesCreateResult,
        Object(
            &[
                optional("ok", &Boolean),
                required("name", &Text),
                required("path", &Text),
                optional("soul_written", &Boolean),
                optional("model_set", &Boolean),
                required("mirrored", &Named(&ProfileMirrored::MODEL)),
                optional("warnings", &List(&Text, usize::MAX)),
                optional(
                    "receipt",
                    &Union(&[Named(&ProfileCreateReceipt::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ProfilesDescribeResult,
        Object(
            &[
                required("name", &Text),
                optional("description", &Text),
                optional("soul", &Text),
                required("model", &Named(&ProfileModelPin::MODEL)),
                optional("skills", &List(&Named(&CapabilityEntry::MODEL), usize::MAX)),
                optional("toolsets", &List(&Named(&ToolsetEntry::MODEL), usize::MAX)),
                optional("toolsets_pinned", &Boolean),
                optional(
                    "mcp_servers",
                    &List(&Named(&McpServerEntry::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        ProfilesGetAssetParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("asset", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesGetAssetResult,
        Object(
            &[
                required("found", &Boolean),
                optional("mime", &Union(&[Text, Null])),
                optional("size", &Union(&[Integer, Null])),
                optional("data", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("include_sessions", &Union(&[Boolean, Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesListResult,
        Object(
            &[
                optional("profiles", &List(&Named(&ProfileRow::MODEL), usize::MAX)),
                optional("bot_mode_protocol", &Boolean),
                optional("install_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        ProfilesSetAssetParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("asset", &Union(&[Text, Null])),
                optional("data", &Union(&[Text, Null])),
                optional("clear", &Union(&[Boolean, Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProfilesSetAssetResult,
        Object(
            &[
                optional("ok", &Boolean),
                required("asset", &Text),
                optional("size", &Integer),
                optional("removed", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionForeignIdParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionForeignImportResult,
        Object(
            &[
                required("session_id", &Text),
                optional("already_imported", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        SessionForeignListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("source", &Union(&[Named(&ForeignSource::MODEL), Null])),
                optional("offset", &Union(&[Integer, Null])),
                optional("limit", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionForeignListResult,
        Object(
            &[
                optional(
                    "sessions",
                    &List(&Named(&ForeignSessionRow::MODEL), usize::MAX)
                ),
                optional("next_offset", &Union(&[Integer, Null])),
                required("host", &Text),
                optional("unreadable", &Integer)
            ],
            false
        )
    );
    wire_type!(
        SessionForeignPreviewResult,
        Object(
            &[
                optional("messages", &List(&Named(&ForeignTurn::MODEL), usize::MAX)),
                optional("total", &Integer),
                optional("truncated", &Boolean),
                optional("already_imported", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SubagentIdParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("subagent_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        SubagentInterruptResult,
        Object(
            &[required("found", &Boolean), required("subagent_id", &Text)],
            false
        )
    );
    wire_type!(
        SubagentListResult,
        Object(
            &[
                optional(
                    "subagents",
                    &List(&Named(&SubagentSnapshot::MODEL), usize::MAX)
                ),
                optional(
                    "delegations",
                    &List(&Named(&FailedDelegation::MODEL), usize::MAX)
                ),
                optional(
                    "outcomes",
                    &List(&Named(&DelegationOutcome::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        SubagentRosterEntry,
        Object(
            &[
                required("session_id", &Text),
                optional("subagents", &Integer),
                optional("background", &Integer),
                optional(
                    "tasks",
                    &List(&Named(&SubagentRosterTask::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        SubagentRosterResult,
        Object(
            &[optional(
                "sessions",
                &List(&Named(&SubagentRosterEntry::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        SubagentRosterTask,
        Object(
            &[
                required("subagent_id", &Text),
                required("goal", &Text),
                required("status", &Named(&common::SubagentStatus::MODEL)),
                required("started_at", &Union(&[Number, Null]))
            ],
            false
        )
    );
    wire_type!(
        SubagentSnapshot,
        Object(
            &[
                required("subagent_id", &Text),
                optional("parent_id", &Union(&[Text, Null])),
                optional("depth", &Union(&[Integer, Null])),
                optional("goal", &Union(&[Text, Null])),
                optional("delegation_id", &Union(&[Text, Null])),
                optional("task_index", &Union(&[Integer, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional(
                    "status",
                    &Union(&[Named(&common::SubagentStatus::MODEL), Null])
                ),
                optional("tool_count", &Union(&[Integer, Null])),
                optional("last_tool", &Union(&[Text, Null])),
                optional("accepting_steer", &Union(&[Boolean, Null])),
                optional("child_session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SubagentTailResult,
        Object(
            &[
                required("subagent_id", &Text),
                optional("available", &Boolean),
                optional("text", &Text),
                optional("truncated", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ToolsetEntry,
        Object(
            &[
                required("name", &Text),
                optional("enabled", &Boolean),
                optional("label", &Text),
                optional("description", &Text),
                optional("tool_count", &Integer)
            ],
            false
        )
    );
    wire_type!(
        UiMetaConflict,
        Object(
            &[optional("expected", &Any), optional("actual", &Integer)],
            false
        )
    );
}

/// Session-bound composer requests. Do not send a host working directory
/// alongside the token: the owner selects the session workspace.
#[derive(serde::Serialize)]
pub struct CompletePath<'a> {
    pub session_id: &'a str,
    pub word: &'a str,
}
#[derive(serde::Serialize)]
pub struct CompleteSlash<'a> {
    pub session_id: &'a str,
    pub text: &'a str,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct CompletionItem {
    pub text: String,
    #[serde(default)]
    pub display: String,
    #[serde(default)]
    pub meta: String,
    pub kind: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct CompletionItemsResult {
    #[serde(default)]
    pub items: Vec<CompletionItem>,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct CompleteSlashResult {
    #[serde(default)]
    pub items: Vec<CompletionItem>,
    pub replace_from: Option<usize>,
}
