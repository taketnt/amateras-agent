//! Structural validation of JSON request bodies before host dispatch.
//! Policy, defaults and cross-field constraints belong to the selected handler.
use serde_json::Value;
pub struct Field {
    pub name: &'static str,
    pub shape: &'static str,
    pub required: bool,
    pub nullable: bool,
    minimum: Option<i64>,
    length: Option<usize>,
}
impl Field {
    const fn new(name: &'static str, shape: &'static str, required: bool, nullable: bool) -> Self {
        Self {
            name,
            shape,
            required,
            nullable,
            minimum: None,
            length: None,
        }
    }
    const fn nonnegative(mut self) -> Self {
        self.minimum = Some(0);
        self
    }
    const fn bounded(mut self, n: usize) -> Self {
        self.length = Some(n);
        self
    }
}
pub const MODELS: &[(&str, bool, &[Field])] = &[
    (
        "ChatImageUpload",
        false,
        &[
            Field::new("data_url", "str", true, false),
            Field::new("filename", "str", false, true),
        ],
    ),
    (
        "AdoptDesktopHalf",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("profile", "str", true, false),
        ],
    ),
    (
        "ApplyBody",
        true,
        &[
            Field::new("address", "str", false, true),
            Field::new("keep_webapp_address", "bool", false, false),
            Field::new("force_interrupt", "bool", false, false),
            Field::new("expect", "str", false, true),
        ],
    ),
    (
        "AudioTranscriptionRequest",
        false,
        &[
            Field::new("data_url", "str", true, false),
            Field::new("mime_type", "str", false, true),
        ],
    ),
    (
        "AutomationBlueprintInstantiate",
        false,
        &[
            Field::new("blueprint", "str", true, false),
            Field::new("values", "dict[str, Any]", false, false),
        ],
    ),
    (
        "BackupRequest",
        false,
        &[
            Field::new("output", "str", false, true),
            Field::new("routines_paused", "bool", false, false),
        ],
    ),
    (
        "BrowsedDownloadBody",
        false,
        &[
            Field::new("repo", "str", true, false),
            Field::new("paths", "list[str]", true, false),
        ],
    ),
    (
        "BulkDeleteSessions",
        false,
        &[
            Field::new("ids", "list[str]", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ConfigUpdate",
        false,
        &[
            Field::new("config", "dict", true, false),
            Field::new("profile", "str", false, true),
            Field::new("unset", "list[list[str]]", false, false),
        ],
    ),
    (
        "CredentialPoolAdd",
        false,
        &[
            Field::new("provider", "str", true, false),
            Field::new("api_key", "str", true, false),
            Field::new("label", "str", false, true),
        ],
    ),
    (
        "CronJobCreate",
        false,
        &[
            Field::new("paused", "StrictBool", false, false),
            Field::new("paused_reason", "str", false, true),
            Field::new("prompt", "str", false, false),
            Field::new("schedule", "str", true, false),
            Field::new("name", "str", false, false),
            Field::new("deliver", "str", false, false),
            Field::new("repeat", "int | str", false, true),
            Field::new("skills", "list[str]", false, true),
            Field::new("model", "str", false, true),
            Field::new("provider", "str", false, true),
            Field::new("base_url", "str", false, true),
            Field::new("script", "str", false, true),
            Field::new("context_from", "Any", false, true),
            Field::new("enabled_toolsets", "list[str]", false, true),
            Field::new("workdir", "str", false, true),
            Field::new("no_agent", "bool", false, false),
            Field::new("timezone", "str", false, true),
            Field::new("grace_minutes", "int | str", false, true),
            Field::new("catch_up", "StrictBool", false, true),
            Field::new("wrap_response", "StrictBool", false, true),
        ],
    ),
    (
        "CronJobUpdate",
        false,
        &[Field::new("updates", "dict", true, false)],
    ),
    (
        "CuratorPause",
        false,
        &[Field::new("paused", "bool", true, false)],
    ),
    (
        "CustomEndpointModelDetail",
        false,
        &[
            Field::new("id", "str", true, false),
            Field::new("canonical_model", "str", false, true),
            Field::new("reasoning_effort", "str", false, true),
        ],
    ),
    (
        "CustomEndpointUpdate",
        false,
        &[
            Field::new("id", "str", false, false),
            Field::new("name", "str", true, false),
            Field::new("base_url", "str", true, false),
            Field::new("model", "str", true, false),
            Field::new("api_key", "str", false, true),
            Field::new(
                "api_mode",
                "Literal[\"\", \"chat_completions\", \"codex_responses\", \"anthropic_messages\"]",
                false,
                true,
            ),
            Field::new("context_length", "int", false, true),
            Field::new("discover_models", "bool", false, false),
            Field::new("make_default", "bool", false, false),
            Field::new("models", "list[str]", false, true),
            Field::new(
                "model_details",
                "list[CustomEndpointModelDetail]",
                false,
                true,
            ),
        ],
    ),
    (
        "DebugShareRequest",
        false,
        &[Field::new("lines", "int", false, false)],
    ),
    (
        "DelegationBackendSelect",
        false,
        &[
            Field::new("backend", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "DelegationModelMapUpdate",
        false,
        &[
            Field::new("options", "list[dict[str, Any]]", true, false),
            Field::new("default", "str", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "DelegationProfileRoutesUpdate",
        false,
        &[
            Field::new("profiles", "list[dict[str, Any]]", true, false),
            Field::new("default", "str", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "EnvVarDelete",
        false,
        &[
            Field::new("key", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "EnvVarReveal",
        false,
        &[
            Field::new("key", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "EnvVarUpdate",
        false,
        &[
            Field::new("key", "str", true, false),
            Field::new("value", "str", true, false),
            Field::new("profile", "str", false, true),
            Field::new("api_key", "str", false, false),
            Field::new("provider_setup", "bool", false, false),
        ],
    ),
    (
        "FileTicketRequest",
        false,
        &[
            Field::new("route", "Literal[\"download\", \"stream\"]", true, false),
            Field::new("path", "str", true, false),
            Field::new("profile", "str", false, true),
            Field::new("session_id", "str", false, true),
        ],
    ),
    (
        "FontSetBody",
        false,
        &[Field::new("font", "str", true, false)],
    ),
    (
        "FsRename",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("name", "str", true, false),
        ],
    ),
    (
        "FsWriteText",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("content", "str", true, false),
            Field::new("session_id", "str", false, true),
            Field::new("exact", "bool", false, false),
        ],
    ),
    (
        "GitBranchSwitchBody",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("branch", "str", true, false),
        ],
    ),
    (
        "GitCommitBody",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("message", "str", true, false),
            Field::new("push", "bool", false, false),
        ],
    ),
    (
        "GitFileBody",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("file", "str", false, true),
        ],
    ),
    (
        "GitPathBody",
        false,
        &[Field::new("path", "str", true, false)],
    ),
    (
        "GitPrListBody",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("branches", "list[str]", false, false),
            Field::new("numbers", "list[int]", false, false),
        ],
    ),
    (
        "GitWorktreeAddBody",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("name", "str", false, true),
            Field::new("branch", "str", false, true),
            Field::new("base", "str", false, true),
            Field::new("existingBranch", "str", false, true),
            Field::new("ignoreDiskSpace", "bool", false, false),
        ],
    ),
    (
        "GitWorktreeRemoveBody",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("worktreePath", "str", true, false),
            Field::new("force", "bool", false, false),
        ],
    ),
    (
        "HookCreate",
        false,
        &[
            Field::new("event", "str", true, false),
            Field::new("command", "str", true, false),
            Field::new("matcher", "str", false, true),
            Field::new("timeout", "int", false, true),
            Field::new("approve", "bool", false, false),
        ],
    ),
    (
        "HookDelete",
        false,
        &[
            Field::new("event", "str", true, false),
            Field::new("command", "str", true, false),
        ],
    ),
    (
        "ImportRequest",
        false,
        &[
            Field::new("archive", "str", true, false),
            Field::new("force", "bool", false, false),
            Field::new("keep_host", "bool", false, false),
            Field::new("request_key", "str", false, true),
        ],
    ),
    (
        "JobIdBody",
        false,
        &[Field::new("job_id", "str", true, false)],
    ),
    (
        "LearningNodeEdit",
        false,
        &[
            Field::new("id", "str", true, false),
            Field::new("content", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "LearningNodeRef",
        false,
        &[
            Field::new("id", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "MCPEnabledToggle",
        false,
        &[
            Field::new("enabled", "bool", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "MCPServerCreate",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("url", "str", false, true),
            Field::new("command", "str", false, true),
            Field::new("args", "list[str]", false, false),
            Field::new("env", "dict[str, str]", false, false),
            Field::new("auth", "str", false, true),
            Field::new("bearer_token", "SecretStr", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "MCPServerToolsUpdate",
        false,
        &[
            Field::new("include", "list[str]", false, true),
            Field::new("exclude", "list[str]", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "MCPServersReplace",
        false,
        &[
            Field::new("servers", "dict[str, dict[str, Any]]", false, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ManagedDirectoryCreate",
        false,
        &[Field::new("path", "str", true, false)],
    ),
    (
        "ManagedFileDelete",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("recursive", "bool", false, false),
        ],
    ),
    (
        "ManagedFileUpload",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("data_url", "str", true, false),
            Field::new("overwrite", "bool", false, false),
        ],
    ),
    (
        "MemoryProviderConfigUpdate",
        false,
        &[Field::new("values", "dict[str, Any]", false, false)],
    ),
    (
        "MemoryProviderSelect",
        false,
        &[Field::new("provider", "str", true, false)],
    ),
    (
        "MemoryProviderSetupRequest",
        false,
        &[Field::new("values", "dict[str, Any]", false, false)],
    ),
    (
        "MemoryReset",
        false,
        &[Field::new("target", "str", false, false)],
    ),
    (
        "MessagingCatalogInstall",
        false,
        &[Field::new("profile", "str", false, true)],
    ),
    (
        "MessagingPlatformUpdate",
        false,
        &[
            Field::new("enabled", "bool", false, true),
            Field::new("env", "dict[str, str]", false, false),
            Field::new("clear_env", "list[str]", false, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "MoaConfigPayload",
        false,
        &[
            Field::new("reference_timeout", "float", false, true),
            Field::new(
                "degraded_reference_policy",
                "Literal[\"loud\", \"silent\"]",
                false,
                false,
            ),
            Field::new("default_preset", "str", false, false),
            Field::new("active_preset", "str", false, false),
            Field::new("presets", "dict[str, MoaPresetPayload]", false, false),
            Field::new("reference_models", "list[MoaModelSlot]", false, false),
            Field::new("aggregator", "MoaModelSlot", false, false),
            Field::new("reference_temperature", "float", false, true),
            Field::new("aggregator_temperature", "float", false, true),
            Field::new("fanout", "str", false, true),
            Field::new("enabled", "bool", false, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "MoaModelSlot",
        false,
        &[
            Field::new("provider", "str", false, false),
            Field::new("model", "str", false, false),
            Field::new("reasoning_effort", "str", false, true),
            Field::new("enabled", "bool", false, false),
        ],
    ),
    (
        "MoaPresetPayload",
        false,
        &[
            Field::new("reference_timeout", "float", false, true),
            Field::new(
                "degraded_reference_policy",
                "Literal[\"loud\", \"silent\"]",
                false,
                false,
            ),
            Field::new("reference_models", "list[MoaModelSlot]", false, false),
            Field::new("aggregator", "MoaModelSlot", false, false),
            Field::new("reference_temperature", "float", false, true),
            Field::new("aggregator_temperature", "float", false, true),
            Field::new("fanout", "str", false, true),
            Field::new("enabled", "bool", false, false),
        ],
    ),
    (
        "ModelActivateBody",
        false,
        &[Field::new("model_id", "str", true, false)],
    ),
    (
        "ModelAssignment",
        false,
        &[
            Field::new("scope", "str", true, false),
            Field::new("provider", "str", true, false),
            Field::new("model", "str", true, false),
            Field::new("task", "str", false, false),
            Field::new("reasoning_effort", "str", false, true),
            Field::new("base_url", "str", false, false),
            Field::new("api_key", "str", false, false),
            Field::new("confirm_expensive_model", "bool", false, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ModelDownloadBody",
        false,
        &[Field::new("model_id", "str", true, false)],
    ),
    (
        "ModelEjectBody",
        false,
        &[Field::new("model_id", "str", true, false)],
    ),
    (
        "OAuthStartBody",
        false,
        &[Field::new("account", "str", false, true)],
    ),
    (
        "OAuthSubmitBody",
        false,
        &[
            Field::new("session_id", "str", true, false),
            Field::new("code", "str", true, false),
        ],
    ),
    (
        "PairingApprove",
        false,
        &[
            Field::new("platform", "str", true, false),
            Field::new("code", "str", false, false),
            Field::new("request_id", "str", false, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "PairingRevoke",
        false,
        &[
            Field::new("platform", "str", true, false),
            Field::new("user_id", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "PendingMemoryActionBody",
        false,
        &[Field::new("ids", "list[str]", false, true)],
    ),
    (
        "PreferencesPatch",
        false,
        &[
            Field::new("values", "dict[str, Optional[str]]", false, false),
            Field::new("bases", "dict[str, Optional[str]]", false, false),
            Field::new("seed", "bool", false, false),
        ],
    ),
    (
        "ProfileActiveUpdate",
        false,
        &[Field::new("name", "str", true, false)],
    ),
    (
        "ProfileCreate",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("soul", "str", false, true),
            Field::new("clone_from", "str", false, true),
            Field::new("clone_from_default", "bool", false, false),
            Field::new("clone_all", "bool", false, false),
            Field::new("clone_channels", "bool", false, false),
            Field::new("no_skills", "bool", false, false),
            Field::new("description", "str", false, true),
            Field::new("provider", "str", false, true),
            Field::new("model", "str", false, true),
            Field::new("mcp_servers", "list[MCPServerCreate]", false, false),
            Field::new("keep_skills", "list[str]", false, false),
            Field::new("mirror_credentials", "bool", false, false),
            Field::new("share_auth", "bool", false, false),
            Field::new("hub_skills", "list[str]", false, false),
        ],
    ),
    (
        "ProfileDescribeAuto",
        false,
        &[Field::new("overwrite", "bool", false, false)],
    ),
    (
        "ProfileDescriptionUpdate",
        false,
        &[Field::new("description", "str", false, false)],
    ),
    (
        "ProfileExport",
        false,
        &[
            Field::new("extra_files", "dict[str, str]", false, false),
            Field::new("output", "str", false, false),
        ],
    ),
    (
        "ProfileImport",
        false,
        &[
            Field::new("archive", "str", true, false),
            Field::new("name", "str", false, true),
        ],
    ),
    (
        "ProfileModelUpdate",
        false,
        &[
            Field::new("provider", "str", true, false),
            Field::new("model", "str", true, false),
        ],
    ),
    (
        "ProfileRename",
        false,
        &[Field::new("new_name", "str", true, false)],
    ),
    (
        "ProfileSoulUpdate",
        false,
        &[Field::new("content", "str", true, false)],
    ),
    (
        "ProjectMembershipEdit",
        true,
        &[
            Field::new(
                "state",
                "Literal[\"assigned\", \"detached\", \"auto\"]",
                true,
                false,
            ),
            Field::new("project_id", "str", false, true),
        ],
    ),
    (
        "QuickstartBody",
        false,
        &[Field::new("model_id", "str", false, true)],
    ),
    (
        "RawConfigUpdate",
        false,
        &[
            Field::new("yaml_text", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ReportExportBody",
        false,
        &[
            Field::new("path", "str", true, false),
            Field::new("content", "str", true, false),
            Field::new("formats", "list[str]", false, false),
            Field::new("session_id", "str", false, true),
        ],
    ),
    (
        "RuntimeInstallBody",
        false,
        &[Field::new("backend", "str", false, true)],
    ),
    (
        "STTLeaseRequest",
        false,
        &[
            Field::new("lease", "str", true, false),
            Field::new("active", "bool", false, false),
        ],
    ),
    (
        "ServerActionBody",
        false,
        &[Field::new("action", "str", true, false)],
    ),
    (
        "SessionImport",
        false,
        &[
            Field::new("request_id", "str", false, true),
            Field::new("expected_revision", "StrictInt", false, true).nonnegative(),
            Field::new("sessions", "list[dict[str, Any]]", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "SessionOwnerBackfill",
        false,
        &[Field::new("profile", "str", false, true)],
    ),
    (
        "SessionPrScanBody",
        false,
        &[Field::new("ids", "list[str]", false, false)],
    ),
    (
        "SessionPrune",
        false,
        &[
            Field::new("older_than_days", "float", false, true),
            Field::new("source", "str", false, true),
            Field::new("profile", "str", false, true),
            Field::new("started_before", "float", false, true),
            Field::new("started_after", "float", false, true),
            Field::new("title_like", "str", false, true),
            Field::new("end_reason", "str", false, true),
            Field::new("cwd_prefix", "str", false, true),
            Field::new("min_messages", "int", false, true),
            Field::new("max_messages", "int", false, true),
            Field::new("model_like", "str", false, true),
            Field::new("provider", "str", false, true),
            Field::new("user_id", "str", false, true),
            Field::new("chat_id", "str", false, true),
            Field::new("chat_type", "str", false, true),
            Field::new("branch_like", "str", false, true),
            Field::new("min_tokens", "int", false, true),
            Field::new("max_tokens", "int", false, true),
            Field::new("min_cost", "float", false, true),
            Field::new("max_cost", "float", false, true),
            Field::new("min_tool_calls", "int", false, true),
            Field::new("max_tool_calls", "int", false, true),
            Field::new("include_archived", "bool", false, false),
            Field::new("dry_run", "bool", false, false),
        ],
    ),
    (
        "SessionRename",
        false,
        &[
            Field::new("request_id", "str", false, true),
            Field::new("expected_revision", "StrictInt", false, true).nonnegative(),
            Field::new("expected_generation", "StrictInt", false, true).nonnegative(),
            Field::new("title", "str", false, true),
            Field::new("archived", "StrictBool", false, true),
            Field::new("hidden", "StrictBool", false, true),
            Field::new("pinned", "StrictBool", false, true),
            Field::new("unread", "StrictBool", false, true),
            Field::new("project_membership", "ProjectMembershipEdit", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "SideloadBody",
        false,
        &[Field::new("path", "str", true, false)],
    ),
    (
        "SkillContentUpdate",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("content", "str", true, false),
            Field::new("profile", "str", false, true),
            Field::new("path", "str", false, true),
        ],
    ),
    (
        "SkillCreate",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("content", "str", true, false),
            Field::new("category", "str", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "SkillInstallRequest",
        false,
        &[
            Field::new("identifier", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "SkillLock",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("locked", "bool", true, false),
            Field::new("profile", "str", false, true),
            Field::new("path", "str", false, true),
        ],
    ),
    (
        "SkillToggle",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("enabled", "bool", true, false),
            Field::new("profile", "str", false, true),
            Field::new("path", "str", false, true),
        ],
    ),
    (
        "SkillUninstallRequest",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "SkillsUpdateRequest",
        false,
        &[Field::new("profile", "str", false, true)],
    ),
    (
        "StartBody",
        false,
        &[
            Field::new("mode", "str", true, false),
            Field::new("public_url", "str", false, true),
        ],
    ),
    (
        "TTSLeaseRequest",
        false,
        &[
            Field::new("lease", "str", true, false),
            Field::new("active", "bool", false, false),
        ],
    ),
    (
        "TTSSpeakRequest",
        false,
        &[Field::new("text", "str", true, false)],
    ),
    (
        "TelegramOnboardingApply",
        false,
        &[
            Field::new("allowed_user_ids", "list[str]", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "TelegramOnboardingStart",
        false,
        &[Field::new("bot_name", "str", false, true)],
    ),
    (
        "TerminalBackendSelect",
        false,
        &[
            Field::new("backend", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ThemeSetBody",
        false,
        &[Field::new("name", "str", true, false)],
    ),
    (
        "ToolsetEnvUpdate",
        false,
        &[
            Field::new("env", "dict[str, str]", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ToolsetModelSelect",
        false,
        &[
            Field::new("model", "str", true, false),
            Field::new("provider", "str", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ToolsetPostSetup",
        false,
        &[
            Field::new("key", "str", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ToolsetProviderSelect",
        false,
        &[
            Field::new("provider", "str", true, false),
            Field::new("capability", "str", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "ToolsetToggle",
        false,
        &[
            Field::new("enabled", "bool", true, false),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "VoiceLiveReleaseRequest",
        false,
        &[
            Field::new("engine", "str", false, false),
            Field::new("release_id", "str", false, false),
        ],
    ),
    (
        "VoiceLiveSessionRequest",
        false,
        &[
            Field::new("engine", "str", false, false),
            Field::new("sdp", "str", false, false),
            Field::new("history", "list[Any]", false, true),
            Field::new("model", "str", false, true),
            Field::new("voice", "str", false, true),
            Field::new("resume_handle", "str", false, false),
            Field::new("no_search", "bool", false, false),
        ],
    ),
    (
        "WebhookCreate",
        false,
        &[
            Field::new("name", "str", true, false),
            Field::new("description", "str", false, true),
            Field::new("events", "list[str]", false, false),
            Field::new("prompt", "str", false, true),
            Field::new("script", "str", false, true),
            Field::new("skills", "list[str]", false, false),
            Field::new("deliver", "str", false, false),
            Field::new("deliver_only", "bool", false, false),
            Field::new("deliver_chat_id", "str", false, true),
            Field::new("secret", "str", false, true),
            Field::new(
                "signature",
                "Literal[\"generic\", \"github\", \"gitlab\", \"linear\"]",
                false,
                true,
            ),
        ],
    ),
    (
        "WebhookEnabledToggle",
        false,
        &[Field::new("enabled", "bool", true, false)],
    ),
    (
        "WhatsAppOnboardingApply",
        false,
        &[
            Field::new("mode", "str", false, true),
            Field::new("allowed_users", "str", false, true),
            Field::new("profile", "str", false, true),
        ],
    ),
    (
        "WhatsAppOnboardingStart",
        false,
        &[
            Field::new("mode", "str", false, true),
            Field::new("allowed_users", "str", false, true),
            Field::new("profile", "str", false, true),
            Field::new("reset_session", "bool", false, false),
        ],
    ),
    (
        "_AgentPluginInstallBody",
        false,
        &[
            Field::new("identifier", "str", true, false),
            Field::new("force", "bool", false, false),
            Field::new("enable", "bool", false, false),
            Field::new("catalog_name", "str", false, true),
            Field::new("ref", "str", false, true),
            Field::new("inspected_sha", "str", false, true),
            Field::new(
                "capability_consent",
                "_PluginCapabilityConsentBody",
                false,
                true,
            ),
        ],
    ),
    (
        "_NativeLogoutBody",
        false,
        &[
            Field::new("login_id", "str", false, false),
            Field::new("token", "str", true, false),
            Field::new("access_token", "str", false, false),
        ],
    ),
    (
        "_NativeRefreshBody",
        false,
        &[
            Field::new("refresh_token", "str", true, false),
            Field::new("provider", "str", false, false),
        ],
    ),
    (
        "_NativeTokenBody",
        false,
        &[
            Field::new("code", "str", true, false),
            Field::new("code_verifier", "str", true, false),
        ],
    ),
    (
        "_PasswordLoginBody",
        false,
        &[
            Field::new("provider", "str", true, false).bounded(128),
            Field::new("username", "str", true, false),
            Field::new("password", "str", true, false),
            Field::new("next", "str", false, false),
        ],
    ),
    (
        "_PluginCapabilityConsentBody",
        false,
        &[
            Field::new("sha", "str", true, false),
            Field::new("hash", "str", true, false),
        ],
    ),
    (
        "_PluginProvidersPutBody",
        false,
        &[
            Field::new("memory_provider", "str", false, true),
            Field::new("context_engine", "str", false, true),
        ],
    ),
    (
        "_PluginVisibilityBody",
        false,
        &[Field::new("hidden", "bool", true, false)],
    ),
];
pub fn schema(name: &str) -> Option<(bool, &'static [Field])> {
    MODELS.iter().find(|x| x.0 == name).map(|x| (x.1, x.2))
}
fn nested<'a>(kind: &'a str, prefix: &str) -> Option<&'a str> {
    kind.strip_prefix(prefix)?.strip_suffix(']')
}
pub fn matches_shape(kind: &str, v: &Value) -> bool {
    match kind {
        "str" | "SecretStr" => v.is_string(),
        "int" | "StrictInt" => v.is_i64() || v.is_u64(),
        "int | str" => v.is_i64() || v.is_u64() || v.is_string(),
        "bool" | "StrictBool" => v.is_boolean(),
        "float" => v.as_f64().is_some_and(f64::is_finite),
        "dict" => v.is_object(),
        "Any" => true,
        _ => {
            if let Some(t) = nested(kind, "list[") {
                return v
                    .as_array()
                    .is_some_and(|a| a.iter().all(|x| matches_shape(t, x)));
            }
            if let Some(t) = nested(kind, "dict[str, ") {
                return v
                    .as_object()
                    .is_some_and(|a| a.values().all(|x| matches_shape(t, x)));
            }
            if let Some(t) = nested(kind, "Literal[") {
                return v
                    .as_str()
                    .is_some_and(|s| t.split(", ").any(|k| k.trim_matches('"') == s));
            }
            if let Some(t) = nested(kind, "Optional[") {
                return v.is_null() || matches_shape(t, v);
            }
            validate(kind, v).is_ok()
        }
    }
}
pub fn validate(model: &str, body: &Value) -> Result<(), &'static str> {
    let map = body.as_object().ok_or("body")?;
    if model == "dict" {
        return Ok(());
    }
    let (strict, fields) = schema(model).ok_or("model")?;
    if strict && map.keys().any(|k| !fields.iter().any(|f| f.name == k)) {
        return Err("unknown field");
    }
    for field in fields {
        let Some(v) = map.get(field.name) else {
            if field.required {
                return Err(field.name);
            }
            continue;
        };
        if v.is_null() && field.nullable {
            continue;
        }
        if !matches_shape(field.shape, v)
            || field
                .minimum
                .is_some_and(|low| v.as_i64().is_none_or(|i| i < low))
            || field
                .length
                .is_some_and(|n| v.as_str().is_none_or(|s| s.chars().count() > n))
        {
            return Err(field.name);
        }
    }
    if model == "ConfigUpdate"
        && body["unset"]
            .as_array()
            .is_some_and(|paths| paths.iter().any(|p| !valid_unset(p)))
    {
        return Err("unset");
    }
    Ok(())
}
pub fn valid_unset(path: &Value) -> bool {
    let Some((last, parents)) = path.as_array().and_then(|p| p.split_last()) else {
        return false;
    };
    last.as_str().is_some_and(|s| !s.trim().is_empty())
        && match parents {
            [a] => a == "personalities",
            [a, b] => a == "agent" && b == "personalities",
            _ => false,
        }
}

fn shape_schema(kind: &str) -> Value {
    use serde_json::json;
    match kind {
        "str" => json!({"type":"string"}),
        "SecretStr" => json!({"type":"string","writeOnly":true,"format":"password"}),
        "int" | "StrictInt" => json!({"type":"integer"}),
        "int | str" => json!({"type":["integer","string"]}),
        "bool" | "StrictBool" => json!({"type":"boolean"}),
        "float" => json!({"type":"number"}),
        "dict" => json!({"type":"object"}),
        "Any" => json!({}),
        _ => {
            if let Some(t) = nested(kind, "list[") {
                return json!({"type":"array","items":shape_schema(t)});
            }
            if let Some(t) = nested(kind, "dict[str, ") {
                return json!({"type":"object","additionalProperties":shape_schema(t)});
            }
            if let Some(t) = nested(kind, "Optional[") {
                return json!({"anyOf":[shape_schema(t),{"type":"null"}]});
            }
            if let Some(t) = nested(kind, "Literal[") {
                return json!({"type":"string","enum":t.split(", ").map(|s|s.trim_matches('"')).collect::<Vec<_>>()});
            }
            json!({"$ref":format!("#/components/schemas/{kind}")})
        }
    }
}
pub fn request_schema(model: &str, required: bool) -> Value {
    let schema = shape_schema(model);
    if required {
        schema
    } else {
        serde_json::json!({"anyOf":[schema,{"type":"null"}]})
    }
}
/// Structural constraints only. Handler-specific rules still apply.
pub fn components() -> Value {
    use serde_json::json;
    let mut out = json!({});
    for &(name, strict, fields) in MODELS {
        let mut properties = json!({});
        let mut required = Vec::new();
        for field in fields {
            let mut schema = shape_schema(field.shape);
            if let Some(n) = field.minimum {
                schema["minimum"] = json!(n)
            }
            if let Some(n) = field.length {
                schema["maxLength"] = json!(n)
            }
            if field.nullable {
                schema = json!({"anyOf":[schema,{"type":"null"}]})
            }
            properties[field.name] = schema;
            if field.required {
                required.push(field.name)
            }
        }
        out[name] = json!({"type":"object","additionalProperties":!strict,"required":required,"properties":properties})
    }
    out
}
