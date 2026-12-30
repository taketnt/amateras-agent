#[derive(serde::Deserialize)]
pub struct SessionControlSnapshot {
    pub revision: String,
    pub updated_at: f64,
    pub goal: Option<serde_json::Value>,
    pub heartbeat: Option<serde_json::Value>,
    pub r#loop: Option<serde_json::Value>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    wire_type!(
        ConfigGetParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("key", &Text),
                optional("cwd", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ConfigGetResult,
        Object(
            &[
                optional("value", &Union(&[Text, Boolean, Null])),
                optional("display", &Union(&[Text, Null])),
                optional("tool_progress", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional(
                    "providers",
                    &Union(&[List(&Named(&ConfigProviderRef::MODEL), usize::MAX), Null])
                ),
                optional("home", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("branch", &Union(&[Text, Null])),
                optional("config", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("prompt", &Union(&[Text, Null])),
                optional("mtime", &Union(&[Number, Null])),
                optional("mcp_rev", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ConfigProviderRef,
        Object(
            &[
                required("id", &Text),
                required("label", &Text),
                optional("aliases", &List(&Text, usize::MAX)),
                optional("authenticated", &Boolean)
            ],
            true
        )
    );
    wire_type!(
        ConfigSetParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("key", &Text),
                optional("value", &Any),
                optional("session_id", &Union(&[Text, Null])),
                optional("scope", &Union(&[Text, Null])),
                optional("confirm_expensive_model", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ConfigSetResult,
        Object(
            &[
                required("key", &Text),
                optional("value", &Union(&[Text, Boolean, Null])),
                optional("warning", &Union(&[Text, Null])),
                optional("confirm_required", &Union(&[Boolean, Null])),
                optional("confirm_message", &Union(&[Text, Null])),
                optional("scope", &Union(&[Text, Null])),
                optional("deferred", &Union(&[Boolean, Null])),
                optional("tool_progress", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("branch", &Union(&[Text, Null])),
                optional("history_reset", &Union(&[Boolean, Null])),
                optional(
                    "info",
                    &Union(&[Named(&common::SessionLiveInfo::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        GoalContractSnapshot,
        Object(
            &[
                optional("outcome", &Text),
                optional("verification", &Text),
                optional("constraints", &Text),
                optional("boundaries", &Text),
                optional("stop_when", &Text)
            ],
            false
        )
    );
    wire_type!(
        GoalGateSnapshot,
        Object(
            &[
                required("command", &Text),
                required("timeout_seconds", &Integer),
                required("max_retries", &Integer),
                required("attempts", &Integer),
                optional("last_exit_code", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        GoalSnapshot,
        Object(
            &[
                required("title", &Text),
                required("status", &Text),
                required("turns_used", &Integer),
                required("max_turns", &Integer),
                required("contract", &Named(&GoalContractSnapshot::MODEL)),
                required("subgoals", &List(&Text, usize::MAX)),
                required("gates", &List(&Named(&GoalGateSnapshot::MODEL), usize::MAX)),
                optional("created_at", &Union(&[Number, Null])),
                optional("updated_at", &Union(&[Number, Null])),
                optional("paused_reason", &Union(&[Text, Null])),
                optional("last_verdict", &Union(&[Text, Null])),
                optional("last_reason", &Union(&[Text, Null])),
                optional(
                    "wait_barrier",
                    &Union(&[
                        Union(&[
                            Named(&WaitBarrierUntil::MODEL),
                            Named(&WaitBarrierTarget::MODEL)
                        ]),
                        Null
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        HeartbeatSnapshot,
        Object(
            &[
                required("prompt", &Text),
                required("status", &Text),
                required("interval_seconds", &Integer),
                required("created_at", &Number),
                required("last_fired_at", &Number),
                required("fire_count", &Integer)
            ],
            false
        )
    );
    wire_type!(
        ImageGenerateParams,
        Object(
            &[
                optional("prompt", &Union(&[Text, Null])),
                optional("aspect_ratio", &Union(&[Text, Null])),
                optional("probe", &Union(&[Any, Null])),
                optional("max_bytes", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        ImageGenerateResult,
        Object(
            &[
                required("available", &Boolean),
                optional("success", &Union(&[Boolean, Null])),
                optional("image", &Union(&[Text, Null])),
                optional("image_data", &Union(&[Text, Null])),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ImageRenderParams,
        Object(
            &[
                required("path", &Text),
                required("cols", &Integer),
                required("rows", &Integer),
                optional("graphics", &Boolean),
                optional("terminal", &Strings(&["kitty", "unicode"]))
            ],
            false
        )
    );
    wire_type!(
        ImageRenderResult,
        Object(
            &[
                required("mode", &Strings(&["kitty", "unicode", "off"])),
                optional("cols", &Union(&[Integer, Null])),
                optional("rows", &Union(&[Integer, Null])),
                optional("color", &Union(&[Text, Null])),
                optional("transmit", &Union(&[Text, Null])),
                optional("placeholder", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "cells",
                    &Union(&[
                        List(&List(&List(&Integer, usize::MAX), usize::MAX), usize::MAX),
                        Null
                    ])
                )
            ],
            false
        )
    );
    wire_type!(
        LoopSnapshot,
        Object(
            &[
                required("prompt", &Text),
                required("status", &Text),
                required("mode", &Text),
                required("interval_seconds", &Number),
                required("current_delay", &Number),
                required("times", &Integer),
                required("until", &Text),
                required("max_ticks", &Integer),
                required("ticks_fired", &Integer),
                required("created_at", &Number),
                required("last_fired_at", &Number),
                required("next_due_at", &Number),
                required("awaiting_response", &Boolean),
                required("deferred_by_goal", &Boolean),
                optional("paused_reason", &Union(&[Text, Null])),
                optional("last_stop_reason", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ModelCapabilities,
        Object(
            &[
                required("fast", &Boolean),
                optional("ultrafast", &Boolean),
                optional("daybreak", &Boolean),
                optional("context_window", &Union(&[Integer, Null])),
                required("reasoning", &Boolean),
                optional("can_disable_reasoning", &Union(&[Boolean, Null])),
                optional("persistent_reasoning", &Boolean),
                optional(
                    "reasoning_efforts",
                    &Union(&[List(&Text, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ModelOptionProvider,
        Object(
            &[
                required("slug", &Text),
                required("name", &Text),
                optional("models", &List(&Text, usize::MAX)),
                optional("total_models", &Union(&[Integer, Null])),
                optional("is_current", &Union(&[Boolean, Null])),
                optional("is_user_defined", &Union(&[Boolean, Null])),
                optional("source", &Union(&[Text, Null])),
                optional("aliases", &Union(&[List(&Text, usize::MAX), Null])),
                optional("api_url", &Union(&[Text, Null])),
                optional("auth_type", &Union(&[Text, Null])),
                optional("authenticated", &Union(&[Boolean, Null])),
                optional("key_env", &Union(&[Text, Null])),
                optional("warning", &Union(&[Text, Null])),
                optional("featured_models", &Union(&[List(&Text, usize::MAX), Null])),
                optional(
                    "capabilities",
                    &Union(&[Map(&Named(&ModelCapabilities::MODEL), usize::MAX), Null])
                ),
                optional("usage_pending", &Union(&[Boolean, Null])),
                optional(
                    "unavailable_models",
                    &Union(&[List(&Text, usize::MAX), Null])
                ),
                optional("usage_basis", &Union(&[Text, Null])),
                optional("usage_basis_name", &Union(&[Text, Null])),
                optional("limit", &Union(&[Named(&ProviderLimit::MODEL), Null])),
                optional("usage", &Union(&[Named(&ProviderUsage::MODEL), Null]))
            ],
            true
        )
    );
    wire_type!(
        ModelOptionsParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("picker_usage", &Boolean),
                optional("session_id", &Union(&[Text, Null])),
                optional("explicit_only", &Boolean),
                optional("include_unconfigured", &Boolean),
                optional("refresh", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ModelOptionsResult,
        Object(
            &[
                required(
                    "providers",
                    &List(&Named(&ModelOptionProvider::MODEL), usize::MAX)
                ),
                optional("model", &Text),
                optional("provider", &Text),
                optional(
                    "serving_fallback",
                    &Union(&[Named(&PickerFallbackRoute::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        PickerFallbackRoute,
        Object(
            &[required("model", &Text), required("provider", &Text)],
            false
        )
    );
    wire_type!(
        ProviderLimit,
        Object(
            &[
                required("scope", &Strings(&["account", "models"])),
                optional("resets_at", &Union(&[Text, Null])),
                optional("models", &Union(&[Map(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        ProviderUsage,
        Object(
            &[
                optional(
                    "windows",
                    &List(&Named(&ProviderUsageWindow::MODEL), usize::MAX)
                ),
                optional(
                    "accounts",
                    &Union(&[List(&Named(&ProviderUsageAccount::MODEL), usize::MAX), Null])
                ),
                optional(
                    "last_known",
                    &Union(&[Named(&ProviderUsageLastKnown::MODEL), Null])
                ),
                optional("on_demand", &Union(&[Boolean, Null])),
                optional("unavailable", &Union(&[Boolean, Null])),
                optional(
                    "model_shares",
                    &Union(&[List(&Named(&ProviderUsageShare::MODEL), usize::MAX), Null])
                ),
                optional(
                    "display_mode",
                    &Union(&[Strings(&["low_only", "persistent"]), Null])
                ),
                optional("precision", &Union(&[Integer, Null])),
                optional("warn_used_percent", &Union(&[Number, Null])),
                optional("danger_used_percent", &Union(&[Number, Null])),
                optional("show_unavailable", &Union(&[Boolean, Null])),
                optional("summary_label", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProviderUsageAccount,
        Object(
            &[
                required("id", &Text),
                optional("label", &Text),
                optional(
                    "windows",
                    &List(&Named(&ProviderUsageWindow::MODEL), usize::MAX)
                ),
                required(
                    "state",
                    &Strings(&["ready", "limited", "unknown", "unavailable"])
                ),
                optional("resets_at", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProviderUsageLastKnown,
        Object(
            &[
                required(
                    "windows",
                    &List(&Named(&ProviderUsageWindow::MODEL), usize::MAX)
                ),
                required("as_of", &Text),
                required("expires_at", &Text),
                required("reason", &Strings(&["throttled", "failed"])),
                required("retry_at", &Text)
            ],
            false
        )
    );
    wire_type!(
        ProviderUsageShare,
        Object(
            &[required("model_id", &Text), required("percent", &Number)],
            false
        )
    );
    wire_type!(
        ProviderUsageWindow,
        Object(
            &[
                required("label", &Text),
                required("used_percent", &Number),
                optional("resets_at", &Union(&[Text, Null])),
                optional("scope", &Strings(&["account", "model"]))
            ],
            false
        )
    );
    wire_type!(
        SessionControlArgs,
        Object(
            &[
                optional("expected_title", &Union(&[Text, Null])),
                optional("expected_created_at", &Union(&[Number, Null])),
                optional("text", &Union(&[Text, Null])),
                optional("index", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionControlDispatch,
        Object(
            &[
                required("type", &Union(&[Text, Null])),
                required("output", &Union(&[Text, Null])),
                required("notice", &Union(&[Text, Null])),
                required("message", &Union(&[Text, Null])),
                required("display", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionControlParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text),
                required("action", &Text),
                optional("args", &Union(&[Named(&SessionControlArgs::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionControlReadParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("session_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        SessionControlReadResult,
        Object(
            &[required("control", &Named(&SessionControlSnapshot::MODEL))],
            false
        )
    );
    wire_type!(
        SessionControlResult,
        Object(
            &[
                required("control", &Named(&SessionControlSnapshot::MODEL)),
                required("dispatch", &Named(&SessionControlDispatch::MODEL)),
                optional("goal_resume", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionControlSnapshot,
        Object(
            &[
                required("goal", &Union(&[Named(&GoalSnapshot::MODEL), Null])),
                required("loop", &Union(&[Named(&LoopSnapshot::MODEL), Null])),
                required(
                    "heartbeat",
                    &Union(&[Named(&HeartbeatSnapshot::MODEL), Null])
                ),
                required("revision", &Text),
                required("updated_at", &Number)
            ],
            false
        )
    );
    wire_type!(
        VerificationEvidenceRow,
        Object(
            &[
                optional("id", &Union(&[Integer, Null])),
                optional("created_at", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("root", &Union(&[Text, Null])),
                optional("command", &Union(&[Text, Null])),
                optional("canonical_command", &Union(&[Text, Null])),
                optional("kind", &Union(&[Text, Null])),
                optional("scope", &Union(&[Text, Null])),
                optional("status", &Union(&[Text, Null])),
                optional("exit_code", &Union(&[Integer, Null])),
                optional("output_summary", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        VerificationStatusInfo,
        Object(
            &[
                required("status", &Text),
                optional(
                    "evidence",
                    &Union(&[Named(&VerificationEvidenceRow::MODEL), Null])
                ),
                optional("root", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null])),
                optional("changed_paths", &Union(&[List(&Text, usize::MAX), Null]))
            ],
            false
        )
    );
    wire_type!(
        VerificationStatusParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null])),
                optional("session_key", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        VerificationStatusResult,
        Object(
            &[required(
                "verification",
                &Named(&VerificationStatusInfo::MODEL)
            )],
            false
        )
    );
    wire_type!(
        WaitBarrierTarget,
        Object(
            &[
                required("type", &Strings(&["session", "pid"])),
                required("target", &Union(&[Text, Integer])),
                optional("reason", &Text)
            ],
            false
        )
    );
    wire_type!(
        WaitBarrierUntil,
        Object(
            &[
                required("type", &Strings(&["until"])),
                required("until_at", &Number),
                optional("reason", &Text)
            ],
            false
        )
    );
}
