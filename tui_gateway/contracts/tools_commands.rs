pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    wire_type!(
        AgentsListParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        AgentsListResult,
        Object(
            &[optional(
                "processes",
                &List(&Named(&AgentProcessRow::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        BrowserManageParams,
        Object(
            &[
                optional("action", &Named(&BrowserAction::MODEL)),
                optional("url", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        BrowserManageResult,
        Object(
            &[
                required("connected", &Boolean),
                optional("url", &Union(&[Text, Null])),
                optional("messages", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        CliExecParams,
        Object(
            &[
                required("argv", &List(&Text, usize::MAX)),
                optional("timeout", &Union(&[Integer, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CliExecResult,
        Object(
            &[
                required("blocked", &Boolean),
                required("code", &Integer),
                required("output", &Text),
                optional("hint", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandDispatchParams,
        Object(
            &[
                required("name", &Text),
                optional("arg", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandDispatchResult,
        Object(
            &[
                required("type", &Named(&DispatchType::MODEL)),
                optional("output", &Union(&[Text, Null])),
                optional("target", &Union(&[Text, Null])),
                optional("message", &Union(&[Text, Null])),
                optional("notice", &Union(&[Text, Null])),
                optional("goal_resume", &Union(&[Text, Null])),
                optional("display", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("status", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandResolveParams,
        Object(
            &[
                optional("name", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandResolveResult,
        Object(
            &[
                required("description", &Text),
                required("canonical", &Text),
                required("category", &Text)
            ],
            false
        )
    );
    wire_type!(
        CommandsCatalogParams,
        Object(
            &[
                optional("session_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandsCatalogResult,
        Object(
            &[
                optional("pairs", &List(&List(&Text, usize::MAX), usize::MAX)),
                optional("sub", &Map(&List(&Text, usize::MAX), usize::MAX)),
                optional("canon", &Map(&Text, usize::MAX)),
                optional(
                    "commands",
                    &Map(&Named(&CommandCatalogMeta::MODEL), usize::MAX)
                ),
                optional(
                    "categories",
                    &List(&Named(&CommandCategory::MODEL), usize::MAX)
                ),
                optional(
                    "skills",
                    &Map(&Named(&SkillCatalogEntry::MODEL), usize::MAX)
                ),
                optional("skill_count", &Integer),
                optional("warning", &Text),
                optional("plugin_discovery_error", &Text),
                optional("plugin_commands", &Map(&Text, usize::MAX)),
                optional("plugin_busy_commands", &List(&Text, usize::MAX)),
                optional("retired", &Map(&Text, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ConfigShowParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        ConfigShowResult,
        Object(
            &[optional(
                "sections",
                &List(&Named(&ConfigSection::MODEL), usize::MAX)
            )],
            true
        )
    );
    wire_type!(
        CronManageParams,
        Object(
            &[
                optional("action", &Named(&CronAction::MODEL)),
                optional("name", &Union(&[Text, Null])),
                optional("include_disabled", &Union(&[Boolean, Text, Null])),
                optional("schedule", &Union(&[Text, Null])),
                optional("prompt", &Union(&[Text, Null])),
                optional("repeat", &Union(&[Integer, Text, Null])),
                optional("continuity", &Union(&[Boolean, Text, Null])),
                optional("deliver", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CronManageResult,
        Object(
            &[
                optional("success", &Union(&[Boolean, Null])),
                optional("error", &Union(&[Text, Null])),
                optional("count", &Union(&[Integer, Null])),
                optional(
                    "jobs",
                    &Union(&[List(&Named(&CronJobRow::MODEL), usize::MAX), Null])
                ),
                optional("scoped", &Union(&[Text, Null])),
                optional("gateway_running", &Union(&[Boolean, Null])),
                optional("warning", &Union(&[Text, Null])),
                optional("job_id", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("skill", &Union(&[Text, Null])),
                optional("skills", &Union(&[List(&Text, usize::MAX), Null])),
                optional("schedule", &Union(&[Text, Null])),
                optional("repeat", &Union(&[Integer, Text, Null])),
                optional("deliver", &Union(&[Text, Null])),
                optional("next_run_at", &Union(&[Text, Null])),
                optional("job", &Union(&[Named(&CronJobRow::MODEL), Null])),
                optional("message", &Union(&[Text, Null])),
                optional("guidance", &Union(&[Any, Null])),
                optional(
                    "removed_job",
                    &Union(&[Named(&CronRemovedJob::MODEL), Null])
                )
            ],
            true
        )
    );
    wire_type!(
        InsightsGetParams,
        Object(
            &[
                optional("days", &Union(&[Integer, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        InsightsGetResult,
        Object(
            &[
                required("days", &Integer),
                required("sessions", &Integer),
                required("messages", &Integer)
            ],
            false
        )
    );
    wire_type!(
        ProcessKillParams,
        Object(
            &[
                required("session_id", &Text),
                required("process_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProcessKillResult,
        Object(
            &[
                required("status", &Named(&ProcessKillStatus::MODEL)),
                optional("session_id", &Union(&[Text, Null])),
                optional("command", &Union(&[Text, Null])),
                optional("exit_code", &Union(&[Integer, Null])),
                optional("completion_reason", &Union(&[Text, Null])),
                optional("termination_source", &Union(&[Text, Null])),
                optional("output", &Union(&[Text, Null])),
                optional("error", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        ProcessListParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProcessListResult,
        Object(
            &[optional(
                "processes",
                &List(&Named(&ProcessEntry::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        ProcessStopParams,
        Object(
            &[
                optional("session_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProcessStopResult,
        Object(
            &[
                required("killed", &Integer),
                optional("delegations", &Integer)
            ],
            false
        )
    );
    wire_type!(
        RollbackDiffParams,
        Object(
            &[
                required("session_id", &Text),
                required("hash", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackDiffResult,
        Object(
            &[
                optional("stat", &Text),
                optional("diff", &Text),
                optional("rendered", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackListParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("undo_since", &Union(&[Number, Null])),
                optional("undo_message_id", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackListResult,
        Object(
            &[
                required("enabled", &Boolean),
                optional(
                    "checkpoints",
                    &List(&Named(&RollbackCheckpoint::MODEL), usize::MAX)
                ),
                optional(
                    "undo_hint",
                    &Union(&[
                        Named(&crate::contracts::common::wire::UndoRollbackHint::MODEL),
                        Null
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        RollbackRestoreParams,
        Object(
            &[
                required("session_id", &Text),
                required("hash", &Text),
                optional("file_path", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null])),
                optional("all", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        RollbackRestoreResult,
        Object(
            &[
                required("success", &Boolean),
                optional("restored_to", &Union(&[Text, Null])),
                optional("reason", &Union(&[Text, Null])),
                optional("directory", &Union(&[Text, Null])),
                optional("file", &Union(&[Text, Null])),
                optional("restored_files", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "skipped_user_edits",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional("skipped_oversize", &Union(&[List(&Text, usize::MAX), Null])),
                optional("failed_deletes", &Union(&[List(&Text, usize::MAX), Null])),
                optional("history_removed", &Union(&[Integer, Null])),
                optional("error", &Union(&[Text, Null])),
                optional("debug", &Union(&[Any, Null]))
            ],
            true
        )
    );
    wire_type!(
        ShellExecParams,
        Object(
            &[
                required("command", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ShellExecResult,
        Object(
            &[
                required("stdout", &Text),
                required("stderr", &Text),
                required("code", &Integer)
            ],
            false
        )
    );
    wire_type!(
        SlashExecParams,
        Object(
            &[
                required("session_id", &Text),
                required("command", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("ask_owner", &Union(&[Text, Null])),
                optional(
                    "attachments",
                    &Union(&[
                        List(
                            &Named(&crate::contracts::prompt_voice::wire::SideAttachment::MODEL),
                            usize::MAX
                        ),
                        Null
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        SlashExecResult,
        Object(
            &[
                optional("output", &Union(&[Text, Null])),
                optional("warning", &Union(&[Text, Null])),
                optional("type", &Union(&[Named(&DispatchType::MODEL), Null])),
                optional("target", &Union(&[Text, Null])),
                optional("message", &Union(&[Text, Null])),
                optional("notice", &Union(&[Text, Null])),
                optional("goal_resume", &Union(&[Text, Null])),
                optional("display", &Union(&[Text, Null])),
                optional("name", &Union(&[Text, Null])),
                optional("status", &Union(&[Text, Null])),
                optional("attachments_used", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        SystemBatteryParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        SystemBatteryResult,
        Object(
            &[
                required("available", &Boolean),
                optional("percent", &Union(&[Integer, Null])),
                optional("plugged", &Union(&[Boolean, Null])),
                optional("category", &Named(&BatteryCategory::MODEL))
            ],
            false
        )
    );
    wire_type!(
        AgentProcessRow,
        Object(
            &[
                required("session_id", &Text),
                required("command", &Text),
                required("status", &Text),
                required("uptime", &Integer)
            ],
            false
        )
    );
    wire_type!(BrowserAction, Strings(&["status", "connect", "disconnect"]));
    wire_type!(
        CanonicalShellExecParams,
        Object(
            &[
                required("session_id", &Text),
                required("command", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandCatalogMeta,
        Object(
            &[
                optional(
                    "argument_mode",
                    &Union(&[Named(&ArgumentMode::MODEL), Null])
                ),
                optional("desktop", &Union(&[Text, Null])),
                optional(
                    "desktop_subcommands",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional("slash_exec", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        CommandCategory,
        Object(
            &[
                required("name", &Text),
                optional("pairs", &List(&List(&Text, usize::MAX), usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        ConfigSection,
        Object(
            &[
                required("title", &Text),
                optional("rows", &List(&List(&Text, usize::MAX), usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        DispatchType,
        Strings(&["exec", "alias", "plugin", "send", "skill", "prefill"])
    );
    wire_type!(
        SkillCatalogEntry,
        Object(
            &[optional("usage", &Integer), optional("origin", &Text)],
            false
        )
    );
    wire_type!(
        CronAction,
        Strings(&["list", "add", "remove", "pause", "resume"])
    );
    wire_type!(
        CronJobRow,
        Object(
            &[
                required("job_id", &Text),
                optional("name", &Text),
                optional("skill", &Union(&[Text, Null])),
                optional("skills", &List(&Text, usize::MAX)),
                optional("prompt_preview", &Text),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional("base_url", &Union(&[Text, Null])),
                optional("schedule", &Text),
                optional("repeat", &Union(&[Integer, Text, Null])),
                optional("deliver", &Union(&[Text, Null])),
                optional("next_run_at", &Union(&[Text, Null])),
                optional("last_run_at", &Union(&[Text, Null])),
                optional("last_status", &Union(&[Text, Null])),
                optional("last_delivery_error", &Union(&[Text, Null])),
                optional(
                    "last_delivery_unverified",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional("last_fire_error", &Union(&[Text, Null])),
                optional("last_error", &Union(&[Text, Null])),
                optional("enabled", &Boolean),
                optional("state", &Union(&[Text, Null])),
                optional("paused_at", &Union(&[Text, Null])),
                optional("paused_reason", &Union(&[Text, Null])),
                optional("workdir", &Union(&[Text, Null])),
                optional("script", &Union(&[Text, Null])),
                optional("reasoning_effort", &Union(&[Text, Null])),
                optional("monitor_script", &Union(&[Text, Null])),
                optional("monitor_url", &Union(&[Text, Null])),
                optional("monitor_state", &Union(&[Any, Null])),
                optional("no_agent", &Union(&[Boolean, Null])),
                optional("enabled_toolsets", &Union(&[List(&Text, usize::MAX), Null])),
                optional("continuity", &Union(&[Boolean, Null])),
                optional("context_from", &Union(&[List(&Text, usize::MAX), Null])),
                optional("attach_to_session", &Union(&[Boolean, Null]))
            ],
            true
        )
    );
    wire_type!(
        CronRemovedJob,
        Object(
            &[
                required("id", &Text),
                optional("name", &Text),
                optional("schedule", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProcessKillStatus,
        Strings(&["killed", "already_exited", "not_found", "error"])
    );
    wire_type!(
        ProcessEntry,
        Object(
            &[
                required("session_id", &Text),
                optional("command", &Text),
                optional("cwd", &Union(&[Text, Null])),
                optional("pid", &Union(&[Integer, Null])),
                optional("owner_task_id", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Text, Null])),
                optional("uptime_seconds", &Union(&[Integer, Null])),
                optional("status", &Text),
                optional("output_preview", &Text),
                optional("output_tail", &Union(&[Text, Null])),
                optional("session_scoped", &Union(&[Boolean, Null])),
                optional("watch_patterns", &Union(&[List(&Text, usize::MAX), Null])),
                optional("watch_hit", &Union(&[Boolean, Null])),
                optional("notify_on_complete", &Union(&[Boolean, Null])),
                optional("exit_code", &Union(&[Integer, Null])),
                optional("exited_at", &Union(&[Number, Null])),
                optional("started_epoch", &Union(&[Number, Null])),
                optional("completion_reason", &Union(&[Text, Null])),
                optional("detached", &Union(&[Boolean, Null]))
            ],
            true
        )
    );
    wire_type!(
        RollbackCheckpoint,
        Object(
            &[
                optional("hash", &Text),
                optional("timestamp", &Text),
                optional("message", &Text)
            ],
            false
        )
    );
    wire_type!(ArgumentMode, Strings(&["options", "text", "mixed"]));
    wire_type!(
        BatteryCategory,
        Strings(&["good", "warn", "bad", "critical", "dim"])
    );
}
