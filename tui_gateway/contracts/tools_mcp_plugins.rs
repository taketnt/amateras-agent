pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    wire_type!(
        LearningDetailResult,
        Object(
            &[
                required("ok", &Boolean),
                optional("message", &Union(&[Text, Null])),
                optional("kind", &Union(&[Text, Null])),
                optional("id", &Union(&[Text, Null])),
                optional("label", &Union(&[Text, Null])),
                optional("content", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        LearningEditParams,
        Object(
            &[
                optional("id", &Union(&[Text, Null])),
                optional("content", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        LearningFramesParams,
        Object(
            &[
                optional("cols", &Union(&[Integer, Null])),
                optional("rows", &Union(&[Integer, Null])),
                optional("frames", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        LearningFramesResult,
        Object(
            &[
                required("frames", &List(&Named(&LearningFrame::MODEL), usize::MAX)),
                required(
                    "legend",
                    &List(&Named(&LearningLegendItem::MODEL), usize::MAX)
                ),
                required(
                    "categories",
                    &List(&Named(&LearningLegendItem::MODEL), usize::MAX)
                ),
                required(
                    "buckets",
                    &List(&Named(&LearningBucketRow::MODEL), usize::MAX)
                ),
                required("summary", &List(&Text, usize::MAX)),
                required("axis", &Named(&LearningAxis::MODEL)),
                required("count", &Integer),
                required("cols", &Integer),
                required("rows", &Integer)
            ],
            false
        )
    );
    wire_type!(
        LearningMutationResult,
        Object(
            &[
                required("ok", &Boolean),
                optional("message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        LearningNodeParams,
        Object(&[optional("id", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        McpCatalogResult,
        Object(
            &[required(
                "servers",
                &List(&Named(&McpCatalogEntry::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        McpOauthCallbackParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                required("session_id", &Text),
                optional("code", &Union(&[Text, Null])),
                optional("state", &Union(&[Text, Null])),
                optional("error", &Union(&[Text, Null])),
                optional("iss", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        McpOauthCallbackResult,
        Object(
            &[
                required("ok", &Boolean),
                optional("session_id", &Union(&[Text, Null])),
                optional("error_message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        McpOauthCancelResult,
        Object(
            &[
                required("ok", &Boolean),
                optional("status", &Union(&[Text, Null])),
                optional("error_message", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        McpOauthFlowParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                required("session_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        McpOauthPollResult,
        Object(
            &[
                required("ok", &Boolean),
                required("status", &Named(&McpOauthPollStatus::MODEL)),
                optional("session_id", &Union(&[Text, Null])),
                optional("error_message", &Union(&[Text, Null])),
                optional("auth_url", &Union(&[Text, Null])),
                optional(
                    "tools",
                    &Union(&[List(&Named(&McpProbeTool::MODEL), usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        McpOauthStartParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                optional("client_redirect_uri", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        McpOauthStartResult,
        Object(
            &[
                required("ok", &Boolean),
                required("session_id", &Text),
                required("auth_url", &Text),
                required("flow", &Text)
            ],
            false
        )
    );
    wire_type!(
        McpServerNameParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text)
            ],
            false
        )
    );
    wire_type!(
        McpServersAddParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                optional("preset", &Union(&[Text, Null])),
                optional("config", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("bearer_token", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        McpServersAddResult,
        Object(
            &[
                required("ok", &Boolean),
                required("name", &Text),
                required("server", &Named(&McpServerSummary::MODEL))
            ],
            false
        )
    );
    wire_type!(
        McpServersListResult,
        Object(
            &[required(
                "servers",
                &List(&Named(&McpServerSummary::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        McpServersRemoveResult,
        Object(
            &[required("ok", &Boolean), required("removed", &Boolean)],
            false
        )
    );
    wire_type!(
        McpServersSetApiKeyParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                required("value", &Text),
                optional("env_var", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        McpServersSetApiKeyResult,
        Object(
            &[
                required("ok", &Boolean),
                required("name", &Text),
                required("env_var", &Text),
                required("server", &Named(&McpServerSummary::MODEL))
            ],
            false
        )
    );
    wire_type!(
        McpServersStatusResult,
        Object(
            &[
                required(
                    "servers",
                    &List(&Named(&McpServerRuntimeRow::MODEL), usize::MAX)
                ),
                required("checked_at", &Integer)
            ],
            false
        )
    );
    wire_type!(
        McpServersTestParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text),
                optional("refresh", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        McpServersTestResult,
        Object(
            &[
                required("ok", &Boolean),
                required("tools", &List(&Named(&McpProbeTool::MODEL), usize::MAX)),
                optional("error", &Union(&[Text, Null])),
                optional("prompts", &Union(&[Integer, Null])),
                optional("resources", &Union(&[Integer, Null])),
                required("oauth_needed", &Boolean),
                optional("oauth_tokens_present", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        PluginCatalogLookupParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("name", &Text)
            ],
            false
        )
    );
    wire_type!(
        PluginCatalogLookupResult,
        Object(
            &[
                required("status", &Named(&PluginCatalogLookupStatus::MODEL)),
                optional(
                    "entry",
                    &Union(&[Named(&PluginCatalogLookupEntry::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(PluginsListParams, Object(&[], false));
    wire_type!(
        PluginsListResult,
        Object(
            &[
                required(
                    "plugins",
                    &List(&Named(&LegacyPluginRow::MODEL), usize::MAX)
                ),
                optional(
                    "toolsets",
                    &Union(&[List(&Named(&PluginToolsetRow::MODEL), usize::MAX), Null])
                ),
                optional(
                    "portable_mcp_servers",
                    &Union(&[List(&Text, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        PluginsManageParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("action", &Named(&PluginsAction::MODEL)),
                optional("key", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("enable", &Union(&[Boolean, Null])),
                optional("identifier", &Union(&[Text, Null])),
                optional("repo", &Union(&[Text, Null])),
                optional("catalog_name", &Union(&[Text, Null])),
                optional("force", &Union(&[Boolean, Null])),
                optional("ref", &Union(&[Text, Null])),
                optional("inspected_sha", &Union(&[Text, Null])),
                optional(
                    "capability_consent",
                    &Union(&[Named(&PluginCapabilityConsent::MODEL), Null])
                ),
                optional("accept_capabilities", &Union(&[Boolean, Null])),
                optional("values", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("names", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        PluginsManageResult,
        Object(
            &[
                optional(
                    "plugins",
                    &Union(&[List(&Named(&AgentPluginRow::MODEL), usize::MAX), Null])
                ),
                optional("user_count", &Union(&[Integer, Null])),
                optional("bundled_count", &Union(&[Integer, Null])),
                optional("ok", &Union(&[Boolean, Null])),
                optional("unchanged", &Union(&[Boolean, Null])),
                optional("restart_required", &Union(&[Boolean, Null])),
                optional("gateway_reloaded", &Union(&[Boolean, Null])),
                optional(
                    "platforms_restarted",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional(
                    "activation",
                    &Union(&[Named(&PluginActivation::MODEL), Null])
                ),
                optional("cleared_memory_provider", &Union(&[Boolean, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("plugin", &Union(&[Named(&AgentPluginRow::MODEL), Null])),
                optional("plugin_name", &Union(&[Text, Null])),
                optional("warnings", &Union(&[List(&Text, usize::MAX), Null])),
                optional("missing_env", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "python_dependencies",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional(
                    "capabilities",
                    &Union(&[Named(&PluginCapabilityDisclosure::MODEL), Null])
                ),
                optional("known_issues", &Union(&[List(&Text, usize::MAX), Null])),
                optional("after_install_path", &Union(&[Text, Null])),
                optional("enabled", &Union(&[Boolean, Null])),
                optional("sha", &Union(&[Text, Null])),
                optional("consent_required", &Union(&[Boolean, Null])),
                optional(
                    "delta",
                    &Union(&[Map(&List(&Text, usize::MAX), usize::MAX), Null])
                ),
                optional("delta_lines", &Union(&[List(&Text, usize::MAX), Null])),
                optional("scan_blocked", &Union(&[Boolean, Null])),
                optional("scan_verdict", &Union(&[Text, Null])),
                optional(
                    "scan_findings",
                    &Union(&[List(&Named(&PluginScanFinding::MODEL), usize::MAX), Null])
                ),
                optional("error", &Union(&[Text, Null])),
                optional("written", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "onboarding",
                    &Union(&[
                        List(&Named(&OnboardingCatalogPlugin::MODEL), usize::MAX),
                        Null
                    ])
                ),
                optional(
                    "presence",
                    &Union(&[
                        List(&Named(&CatalogPluginPresence::MODEL), usize::MAX),
                        Null
                    ])
                ),
                optional("agent", &Union(&[Boolean, Null])),
                optional("desktop", &Union(&[Boolean, Null])),
                optional("agent_name", &Union(&[Text, Null])),
                optional("desktop_name", &Union(&[Text, Null])),
                optional("insecure", &Union(&[Boolean, Null])),
                optional("path", &Union(&[Text, Null])),
                optional("paired_with_agent", &Union(&[Boolean, Null])),
                optional("unpaired_from", &Union(&[Text, Null])),
                optional(
                    "results",
                    &Union(&[List(&Named(&PluginUpdateAllRow::MODEL), usize::MAX), Null])
                ),
                optional(
                    "skipped",
                    &Union(&[List(&Named(&PluginUpdateAllSkip::MODEL), usize::MAX), Null])
                ),
                optional("current", &Union(&[Integer, Null])),
                optional(
                    "check_results",
                    &Union(&[List(&Named(&PluginCheckRow::MODEL), usize::MAX), Null])
                ),
                optional("auto_apply", &Union(&[Boolean, Null])),
                optional("check_hours", &Union(&[Number, Null]))
            ],
            false
        )
    );
    wire_type!(
        ReloadEnvParams,
        Object(
            &[
                optional("session_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ReloadEnvResult,
        Object(&[required("updated", &Integer)], false)
    );
    wire_type!(
        ReloadMcpParams,
        Object(
            &[
                optional("session_id", &Union(&[Text, Null])),
                optional("confirm", &Boolean),
                optional("always", &Boolean),
                optional("answer", &Union(&[Text, Null])),
                optional("rev", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ReloadMcpResult,
        Object(
            &[
                required("status", &Named(&ReloadMcpStatus::MODEL)),
                optional("message", &Union(&[Text, Null])),
                optional("opted_out", &Union(&[Boolean, Null])),
                optional("loaded_rev", &Union(&[Text, Null])),
                optional("coalesced", &Union(&[Boolean, Null])),
                optional("turn_isolation", &Union(&[Boolean, Null])),
                optional("host_ack", &Union(&[Any, Null])),
                optional("session", &Union(&[Named(&ReloadMcpSession::MODEL), Null])),
                optional("unavailable", &Union(&[List(&Text, usize::MAX), Null])),
                optional("session_servers", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        SkillsManageParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("action", &Named(&SkillsAction::MODEL)),
                optional("query", &Union(&[Text, Null])),
                optional("page", &Union(&[Integer, Null])),
                optional("page_size", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        SkillsManageResult,
        Object(
            &[
                optional(
                    "skills",
                    &Union(&[Map(&List(&Text, usize::MAX), usize::MAX), Null])
                ),
                optional(
                    "results",
                    &Union(&[List(&Named(&SkillHubHit::MODEL), usize::MAX), Null])
                ),
                optional("installed", &Union(&[Boolean, Null])),
                optional("name", &Union(&[Text, Null])),
                optional(
                    "items",
                    &Union(&[List(&Named(&SkillBrowseItem::MODEL), usize::MAX), Null])
                ),
                optional("page", &Union(&[Integer, Null])),
                optional("total_pages", &Union(&[Integer, Null])),
                optional("total", &Union(&[Integer, Null])),
                optional("info", &Union(&[Named(&SkillInspectInfo::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        SkillsReloadParams,
        Object(
            &[
                optional("session_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SkillsReloadResult,
        Object(
            &[
                required("output", &Text),
                required("result", &Named(&SkillsReloadDiff::MODEL))
            ],
            false
        )
    );
    wire_type!(
        ToolsConfigureParams,
        Object(
            &[
                required("action", &Named(&ToolsAction::MODEL)),
                required("names", &List(&Text, usize::MAX)),
                optional("session_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ToolsConfigureResult,
        Object(
            &[
                required("changed", &List(&Text, usize::MAX)),
                required("enabled_toolsets", &List(&Text, usize::MAX)),
                optional(
                    "info",
                    &Union(&[
                        Named(&crate::contracts::common::wire::SessionLiveInfo::MODEL),
                        Null
                    ])
                ),
                required("missing_servers", &List(&Text, usize::MAX)),
                required("reset", &Boolean),
                required("unknown", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ToolsShowResult,
        Object(
            &[
                required(
                    "sections",
                    &List(&Named(&ToolShowSection::MODEL), usize::MAX)
                ),
                required("total", &Integer)
            ],
            false
        )
    );
    wire_type!(
        ToolsetsListResult,
        Object(
            &[required(
                "toolsets",
                &List(&Named(&ToolsetRow::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        _SessionScoped,
        Object(&[optional("session_id", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        LearningAxis,
        Object(&[required("start", &Text), required("end", &Text)], false)
    );
    wire_type!(
        LearningBucketRow,
        Object(
            &[
                required("index", &Integer),
                required("label", &Text),
                required("date", &Text),
                required("skills", &Integer),
                required("memories", &Integer),
                required("total", &Integer),
                optional("category", &Union(&[Text, Null])),
                optional("color", &Union(&[Text, Null])),
                required("nodes", &List(&Named(&LearningNodeRow::MODEL), usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        LearningFrame,
        Object(
            &[
                required("reveal", &Number),
                required("date", &Text),
                required("visible", &Integer),
                required("grid", &List(&List(&Any, usize::MAX), usize::MAX)),
                optional("labels", &List(&Map(&Any, usize::MAX), usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        LearningLegendItem,
        Object(
            &[
                required("glyph", &Text),
                required("label", &Text),
                optional("style", &Union(&[Text, Null])),
                optional("color", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        McpCatalogEntry,
        Object(
            &[
                required("description", &Text),
                required("name", &Text),
                optional("connector_slug", &Union(&[Text, Null])),
                required("installed", &Boolean),
                required("enabled", &Boolean),
                required("requires", &List(&Text, usize::MAX)),
                required("transport", &Text)
            ],
            false
        )
    );
    wire_type!(
        McpOauthPollStatus,
        Strings(&["pending", "approved", "error"])
    );
    wire_type!(
        McpProbeTool,
        Object(
            &[
                required("description", &Text),
                required("name", &Text),
                optional("schema_chars", &Union(&[Integer, Null])),
                optional(
                    "annotations",
                    &Union(&[Named(&McpToolAnnotations::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        McpServerRuntimeRow,
        Object(
            &[
                required("name", &Text),
                required("transport", &Text),
                required("tools", &Integer),
                required("connected", &Boolean),
                required("disabled", &Boolean),
                required("status", &Named(&McpRuntimeStatus::MODEL)),
                required("source", &Named(&McpServerSource::MODEL)),
                optional("plugin", &Union(&[Text, Null])),
                optional("needs_auth", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        McpServerSummary,
        Object(
            &[
                optional("description", &Union(&[Text, Null])),
                required("name", &Text),
                required("transport", &Text),
                optional("url", &Union(&[Text, Null])),
                optional("command", &Union(&[Text, Null])),
                required("args", &List(&Text, usize::MAX)),
                required("env", &List(&Text, usize::MAX)),
                optional("auth", &Union(&[Text, Null])),
                optional("oauth_tokens_present", &Union(&[Boolean, Null])),
                required("enabled", &Boolean),
                optional("tools", &Union(&[Any, Null])),
                required("source", &Named(&McpServerSource::MODEL)),
                optional("plugin", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        PluginCatalogLookupStatus,
        Strings(&["found", "invalid_name", "unknown", "unavailable"])
    );
    wire_type!(
        AgentPluginRow,
        Object(
            &[
                required("description", &Text),
                required("name", &Text),
                required("key", &Text),
                required("version", &Text),
                required("source", &Text),
                required("status", &Text),
                required("portable", &Boolean),
                required("install_dir", &Text),
                required("has_desktop_half", &Boolean),
                required(
                    "servers",
                    &List(&Named(&PluginServerRow::MODEL), usize::MAX)
                ),
                optional("catalog_name", &Union(&[Text, Null])),
                optional("catalog_tier", &Union(&[Text, Null])),
                optional("catalog_default", &Union(&[Boolean, Null])),
                optional("installed_source", &Union(&[Text, Null])),
                optional("installed_sha", &Union(&[Text, Null])),
                optional("catalog_sha", &Union(&[Text, Null])),
                optional("catalog_version", &Union(&[Text, Null])),
                optional("update_available", &Union(&[Boolean, Null])),
                optional("update_target", &Union(&[Text, Null])),
                optional("pinned_sha", &Union(&[Text, Null])),
                optional(
                    "settings_schema",
                    &Union(&[List(&Named(&PluginSettingField::MODEL), usize::MAX), Null])
                ),
                optional("tools", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        CatalogPluginPresence,
        Object(
            &[
                required("title", &Text),
                required("name", &Text),
                required(
                    "state",
                    &Named(&crate::contracts::connectors_operation::wire::CatalogAppState::MODEL)
                ),
                required("sentence", &Text),
                required("disclosure", &Text)
            ],
            false
        )
    );
    wire_type!(
        LegacyPluginRow,
        Object(
            &[
                required("name", &Text),
                required("version", &Text),
                required("enabled", &Boolean),
                optional("key", &Union(&[Text, Null])),
                optional("tools", &Union(&[Integer, Null])),
                optional("hooks", &Union(&[Integer, Null])),
                optional("commands", &Union(&[Integer, Null])),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        OnboardingCatalogPlugin,
        Object(
            &[
                required("title", &Text),
                required("description", &Text),
                required("name", &Text),
                required(
                    "tier",
                    &Named(&crate::contracts::connectors_operation::wire::CatalogTier::MODEL)
                ),
                required("platforms", &List(&Text, usize::MAX)),
                required(
                    "app_state",
                    &Named(&crate::contracts::connectors_operation::wire::CatalogAppState::MODEL)
                ),
                required("sentence", &Text)
            ],
            false
        )
    );
    wire_type!(
        PluginActivation,
        Object(
            &[
                required("name", &Text),
                required("key", &Text),
                optional("activated_now", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("live_now", &Union(&[Named(&PluginLiveNow::MODEL), Null])),
                optional("deferred", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("missing_dependencies", &List(&Text, usize::MAX)),
                optional(
                    "missing_in",
                    &List(&Named(&PluginRestartTarget::MODEL), usize::MAX)
                ),
                optional("load_error", &Union(&[Text, Null])),
                optional("dashboard_api_failed", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        PluginCapabilityConsent,
        Object(&[required("sha", &Text), required("hash", &Text)], false)
    );
    wire_type!(
        PluginCapabilityDisclosure,
        Object(
            &[
                required("declared", &List(&Text, usize::MAX)),
                required("hash", &Text),
                required("descriptions", &Map(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        PluginCatalogLookupEntry,
        Object(
            &[
                required("name", &Text),
                required("repo", &Text),
                required("sha", &Text),
                required("subdir", &Text),
                optional("tier", &Text)
            ],
            false
        )
    );
    wire_type!(
        PluginCheckRow,
        Object(
            &[
                required("name", &Text),
                required("class", &Text),
                optional("current", &Union(&[Text, Null])),
                optional("latest", &Union(&[Text, Null])),
                optional("update_available", &Union(&[Boolean, Null])),
                optional("needs_fixing", &Union(&[Text, Null])),
                optional("min_hermes", &Union(&[Text, Null])),
                optional("reason", &Text)
            ],
            false
        )
    );
    wire_type!(
        PluginScanFinding,
        Object(
            &[
                required("description", &Text),
                required("pattern_id", &Text),
                required("severity", &Text),
                required("category", &Text),
                required("file", &Text),
                required("line", &Integer)
            ],
            false
        )
    );
    wire_type!(
        PluginToolsetRow,
        Object(
            &[
                required("description", &Text),
                required("key", &Text),
                required("label", &Text),
                optional(
                    "default_platforms",
                    &Union(&[List(&Text, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        PluginUpdateAllRow,
        Object(
            &[
                required("name", &Text),
                required("status", &Named(&PluginUpdateAllStatus::MODEL)),
                optional("detail", &Text)
            ],
            false
        )
    );
    wire_type!(
        PluginUpdateAllSkip,
        Object(&[required("name", &Text), required("reason", &Text)], false)
    );
    wire_type!(
        PluginsAction,
        Strings(&[
            "list",
            "toggle",
            "install",
            "inspect",
            "install_desktop",
            "remove_desktop",
            "update",
            "remove",
            "settings",
            "onboarding",
            "presence",
            "update_all",
            "auto_update",
            "check"
        ])
    );
    wire_type!(ReloadMcpSession, Strings(&["applied", "unchanged", "busy"]));
    wire_type!(
        ReloadMcpStatus,
        Strings(&["confirm_required", "cancelled", "reloaded"])
    );
    wire_type!(
        SkillBrowseItem,
        Object(
            &[
                optional("description", &Text),
                optional("name", &Text),
                optional("source", &Text),
                optional("trust", &Union(&[Text, Null])),
                optional("identifier", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        SkillHubHit,
        Object(
            &[required("description", &Text), required("name", &Text)],
            false
        )
    );
    wire_type!(
        SkillInspectInfo,
        Object(
            &[
                optional("description", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("source", &Union(&[Text, Null])),
                optional("identifier", &Union(&[Text, Null])),
                optional("tags", &Union(&[List(&Text, usize::MAX), Null])),
                optional("skill_md_preview", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        SkillsAction,
        Strings(&["list", "search", "install", "browse", "inspect"])
    );
    wire_type!(
        SkillsReloadDiff,
        Object(
            &[
                optional("added", &List(&Named(&SkillCommandRef::MODEL), usize::MAX)),
                optional(
                    "removed",
                    &List(&Named(&SkillCommandRef::MODEL), usize::MAX)
                ),
                optional("unchanged", &List(&Text, usize::MAX)),
                optional("total", &Integer),
                optional("commands", &Integer)
            ],
            true
        )
    );
    wire_type!(
        ToolShowSection,
        Object(
            &[
                required("name", &Text),
                required("tools", &List(&Named(&ToolShowRow::MODEL), usize::MAX))
            ],
            false
        )
    );
    wire_type!(ToolsAction, Strings(&["enable", "disable"]));
    wire_type!(
        ToolsetRow,
        Object(
            &[
                required("description", &Text),
                required("name", &Text),
                required("tool_count", &Integer),
                required("enabled", &Boolean),
                optional("tools", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        LearningNodeRow,
        Object(
            &[
                required("id", &Text),
                required("glyph", &Text),
                required("label", &Text),
                required("fullLabel", &Text),
                required("meta", &Text),
                required("body", &Text),
                required("style", &Text)
            ],
            false
        )
    );
    wire_type!(
        McpRuntimeStatus,
        Strings(&[
            "connected",
            "disabled",
            "connecting",
            "failed",
            "lazy",
            "configured"
        ])
    );
    wire_type!(
        McpToolAnnotations,
        Object(
            &[
                optional("readOnlyHint", &Union(&[Boolean, Null])),
                optional("destructiveHint", &Union(&[Boolean, Null])),
                optional("idempotentHint", &Union(&[Boolean, Null])),
                optional("openWorldHint", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(McpServerSource, Strings(&["config", "plugin"]));
    wire_type!(
        PluginLiveNow,
        Object(
            &[
                optional(
                    "mcp_servers",
                    &List(&Named(&PluginLiveServer::MODEL), usize::MAX)
                ),
                optional("skills", &List(&Named(&PluginLiveSkill::MODEL), usize::MAX)),
                optional("dashboard_apis", &List(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(PluginRestartTarget, Strings(&["gateway", "backend"]));
    wire_type!(
        PluginServerRow,
        Object(
            &[
                required("name", &Text),
                required("state", &Named(&PluginServerState::MODEL)),
                required("sentence", &Text)
            ],
            false
        )
    );
    wire_type!(
        PluginSettingField,
        Object(
            &[
                required("description", &Text),
                required("key", &Text),
                required("type", &Named(&PluginSettingFieldType::MODEL)),
                required("label", &Text),
                required("required", &Boolean),
                optional("value", &Union(&[Any, Null])),
                optional("default", &Union(&[Any, Null])),
                optional("choices", &Union(&[List(&Text, usize::MAX), Null])),
                optional("env", &Union(&[Text, Null])),
                optional("has_value", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        PluginUpdateAllStatus,
        Strings(&["updated", "current", "failed", "needs_review"])
    );
    wire_type!(
        SkillCommandRef,
        Object(
            &[optional("description", &Text), required("name", &Text)],
            false
        )
    );
    wire_type!(
        ToolShowRow,
        Object(
            &[required("description", &Text), required("name", &Text)],
            false
        )
    );
    wire_type!(
        PluginLiveServer,
        Object(
            &[
                required("name", &Text),
                required("connected", &Boolean),
                optional("tools", &List(&Text, usize::MAX)),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        PluginLiveSkill,
        Object(
            &[optional("description", &Text), required("name", &Text)],
            false
        )
    );
    wire_type!(
        PluginServerState,
        Strings(&[
            "connected",
            "app_not_running",
            "hermes_not_connected",
            "endpoint_unavailable",
            "no_interactive_session",
            "version_too_old",
            "missing_app",
            "unsupported_gpu",
            "unknown"
        ])
    );
    wire_type!(
        PluginSettingFieldType,
        Strings(&["string", "number", "boolean", "enum", "secret", "json"])
    );
}
