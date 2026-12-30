#[derive(serde::Deserialize)]
pub struct ConnectionRequestPayload {
    pub op_id: String,
    pub seq: u64,
    pub deadline_at: f64,
    pub timeout_seconds: f64,
    pub targets: Vec<serde_json::Value>,
    pub tool_call_id: Option<String>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    wire_type!(
        CatalogAppState,
        Strings(&["present", "missing_app", "app_not_running", "unknown"])
    );
    wire_type!(
        CatalogApproved,
        Object(
            &[
                required("force", &Boolean),
                required("enable", &Boolean),
                optional("ref", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CatalogScan,
        Object(
            &[
                required("status", &Named(&CatalogScanStatus::MODEL)),
                required("summary", &Text)
            ],
            false
        )
    );
    wire_type!(
        CatalogScanStatus,
        Strings(&["passed", "warnings", "failed"])
    );
    wire_type!(
        CatalogServerError,
        Object(&[required("name", &Text), required("error", &Text)], false)
    );
    wire_type!(CatalogTier, Strings(&["official", "verified", "community"]));
    wire_type!(
        ConnectionActor,
        Strings(&["user", "backend_watcher", "clock"])
    );
    wire_type!(
        ConnectionAnswer,
        Object(
            &[
                optional(
                    "targets",
                    &List(&Named(&ConnectionAnswerTarget::MODEL), usize::MAX)
                ),
                optional(
                    "settled_by",
                    &Union(&[Named(&ConnectionSettleReason::MODEL), Null])
                ),
                optional("said", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(ConnectionAnswerStatus, Strings(&["approved", "skipped"]));
    wire_type!(
        ConnectionAnswerTarget,
        Object(
            &[
                required("name", &Text),
                required("status", &Named(&ConnectionAnswerStatus::MODEL)),
                optional("detail", &Union(&[Text, Null])),
                optional("env", &Union(&[Map(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectionDisplay,
        Object(&[required("suggested", &List(&Text, usize::MAX))], false)
    );
    wire_type!(
        ConnectionOperationParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required(
                    "owner",
                    &Union(&[
                        Named(&common::SessionOwner::MODEL),
                        Named(&common::AccountOwner::MODEL)
                    ])
                ),
                required("op_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        ConnectionOperationStatus,
        Object(
            &[
                required("op_id", &Text),
                required("seq", &Integer),
                required("deadline_at", &Number),
                required("settled", &Boolean),
                optional("settled_at", &Union(&[Number, Null])),
                optional(
                    "settled_by",
                    &Union(&[Named(&ConnectionSettleReason::MODEL), Null])
                ),
                required(
                    "targets",
                    &List(&Named(&ConnectionOperationTarget::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        ConnectionOperationTarget,
        Object(
            &[
                required("name", &Text),
                required("kind", &Named(&ConnectionTargetKind::MODEL)),
                required("action", &Named(&ConnectionTargetAction::MODEL)),
                required("state", &Named(&ConnectionTargetState::MODEL)),
                optional("resolved", &Union(&[Boolean, Null])),
                optional("detail", &Union(&[Text, Null])),
                optional("instructions", &Union(&[Text, Null])),
                optional("discovery_error", &Union(&[Text, Null])),
                optional("connect_url", &Union(&[Text, Null])),
                optional("connection_id", &Union(&[Text, Null])),
                optional("alias", &Union(&[Text, Null])),
                optional("attempt", &Union(&[Text, Null])),
                optional(
                    "required_env",
                    &Union(&[
                        List(&Named(&ConnectionTargetEnvField::MODEL), usize::MAX),
                        Null
                    ])
                ),
                optional(
                    "launch",
                    &Union(&[Named(&ConnectionTargetLaunch::MODEL), Null])
                ),
                optional("tools", &Union(&[List(&Text, usize::MAX), Null])),
                optional("tool_count", &Union(&[Integer, Null])),
                optional("tools_listing", &Union(&[Text, Null])),
                optional("server_instructions", &Union(&[Text, Null])),
                optional("update", &Union(&[Boolean, Null])),
                optional("disabled", &Union(&[Boolean, Null])),
                optional("removed", &Union(&[Boolean, Null])),
                optional("hint", &Union(&[Text, Null])),
                optional("display", &Union(&[Text, Null])),
                optional("description", &Union(&[Text, Null])),
                optional("tier", &Union(&[Named(&CatalogTier::MODEL), Null])),
                optional("platforms", &Union(&[List(&Text, usize::MAX), Null])),
                optional("repo", &Union(&[Text, Null])),
                optional("sha", &Union(&[Text, Null])),
                optional("subdir", &Union(&[Text, Null])),
                optional("scan", &Union(&[Named(&CatalogScan::MODEL), Null])),
                optional("requires_hermes", &Union(&[Text, Null])),
                optional("has_desktop_half", &Union(&[Boolean, Null])),
                optional("target_profile", &Union(&[Text, Null])),
                optional("app_state", &Union(&[Named(&CatalogAppState::MODEL), Null])),
                optional("skill", &Union(&[Text, Null])),
                optional("phase", &Union(&[Named(&InstallPhase::MODEL), Null])),
                optional("approved", &Union(&[Named(&CatalogApproved::MODEL), Null])),
                optional("enabled", &Union(&[Boolean, Null])),
                optional("missing_env", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "server_errors",
                    &Union(&[List(&Named(&CatalogServerError::MODEL), usize::MAX), Null])
                ),
                optional("already_installed", &Union(&[Boolean, Null])),
                optional("upstream_repo", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectionRequestPayload,
        Object(
            &[
                required("op_id", &Text),
                required("seq", &Integer),
                required("deadline_at", &Number),
                required("timeout_seconds", &Number),
                required(
                    "targets",
                    &List(&Named(&ConnectionOperationTarget::MODEL), usize::MAX)
                ),
                optional("tool_call_id", &Union(&[Text, Null])),
                optional("display", &Union(&[Named(&ConnectionDisplay::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectionRespondParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required(
                    "owner",
                    &Union(&[
                        Named(&common::SessionOwner::MODEL),
                        Named(&common::AccountOwner::MODEL)
                    ])
                ),
                required("op_id", &Text),
                required("result", &Named(&ConnectionAnswer::MODEL))
            ],
            false
        )
    );
    wire_type!(
        ConnectionRespondResult,
        Object(
            &[
                required("status", &Strings(&["ok"])),
                required("settled", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ConnectionSettleReason,
        Strings(&["all_resolved", "continue", "deadline", "interrupt"])
    );
    wire_type!(
        ConnectionTargetAction,
        Strings(&[
            "authorize",
            "connect",
            "disable",
            "enable",
            "install",
            "reconnect",
            "remove"
        ])
    );
    wire_type!(
        ConnectionTargetEnvField,
        Object(
            &[
                required("name", &Text),
                required("required", &Boolean),
                required("secret", &Boolean),
                required("default", &Text),
                optional("prompt", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectionTargetKind,
        Strings(&["connector", "mcp", "plugin", "skill"])
    );
    wire_type!(
        ConnectionTargetLaunch,
        Object(
            &[
                required("kind", &Named(&ConnectionTargetLaunchKind::MODEL)),
                required("target", &Text),
                optional("env", &Union(&[List(&Text, usize::MAX), Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("previous_target", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(ConnectionTargetLaunchKind, Strings(&["remote", "stdio"]));
    wire_type!(
        ConnectionTargetState,
        Strings(&[
            "pending",
            "initiated",
            "connected",
            "skipped",
            "failed",
            "expired",
            "not_connected"
        ])
    );
    wire_type!(
        ConnectionUpdatePayload,
        Object(
            &[
                required("op_id", &Text),
                required("seq", &Integer),
                required("deadline_at", &Number),
                required("settled", &Boolean),
                optional("settled_at", &Union(&[Number, Null])),
                optional(
                    "settled_by",
                    &Union(&[Named(&ConnectionSettleReason::MODEL), Null])
                ),
                required(
                    "targets",
                    &List(&Named(&ConnectionOperationTarget::MODEL), usize::MAX)
                ),
                required(
                    "owner",
                    &Union(&[
                        Named(&common::SessionOwner::MODEL),
                        Named(&common::AccountOwner::MODEL)
                    ])
                ),
                optional("target", &Union(&[Text, Null])),
                optional(
                    "from",
                    &Union(&[Named(&ConnectionTargetState::MODEL), Null])
                ),
                optional("to", &Union(&[Named(&ConnectionTargetState::MODEL), Null])),
                optional("actor", &Union(&[Named(&ConnectionActor::MODEL), Null])),
                optional("detail", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ConnectionWakeResult,
        Object(&[required("status", &Strings(&["ok"]))], false)
    );
    wire_type!(
        InstallPhase,
        Strings(&["downloading", "python_packages", "loading_tools"])
    );
}
