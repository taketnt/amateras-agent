#[derive(serde::Deserialize)]
pub struct ConfigGet {
    pub value: Option<serde_json::Value>,
    pub key: Option<String>,
    pub scope: Option<String>,
    pub options: Option<Vec<String>>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::config_free_tier_control::wire as config_free_tier_control;
    use crate::contracts::groups_bot_relay::wire as groups_bot_relay;
    use crate::contracts::profiles_vault_complete_foreign_subagents::wire as profiles;
    wire_type!(
        CanonicalAttachedImageResult,
        Object(
            &[
                optional("name", &Union(&[Text, Null])),
                optional("width", &Union(&[Integer, Null])),
                optional("height", &Union(&[Integer, Null])),
                optional("token_estimate", &Union(&[Integer, Null])),
                required("attached", &Boolean),
                optional("path", &Union(&[Text, Null])),
                optional("count", &Union(&[Integer, Null])),
                optional("remainder", &Union(&[Text, Null])),
                optional("text", &Union(&[Text, Null])),
                optional("bytes", &Union(&[Integer, Null])),
                optional("message", &Union(&[Text, Null])),
                required("mime", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalBotCancelParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text),
                optional("author_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalBotCancelResult,
        Object(
            &[
                required("delivery_id", &Text),
                required("status", &Strings(&["cancelled", "stopping", "finished"])),
                required("receipt_status", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalBotDeliverParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("message", &Text),
                required("id", &Text),
                optional("session_id", &Union(&[Text, Null])),
                optional("author", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("notification_category", &Union(&[Text, Null])),
                optional("presentation", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalConfigGetResult,
        Object(
            &[
                optional("value", &Union(&[Text, Boolean, Null])),
                optional("display", &Union(&[Text, Null])),
                optional("tool_progress", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("provider", &Union(&[Text, Null])),
                optional(
                    "providers",
                    &Union(&[
                        List(
                            &Named(&config_free_tier_control::ConfigProviderRef::MODEL),
                            usize::MAX
                        ),
                        Null
                    ])
                ),
                optional("home", &Union(&[Text, Null])),
                optional("cwd", &Union(&[Text, Null])),
                optional("branch", &Union(&[Text, Null])),
                optional("config", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("prompt", &Union(&[Text, Null])),
                optional("mtime", &Union(&[Number, Null])),
                optional("mcp_rev", &Union(&[Text, Null])),
                optional("key", &Union(&[Text, Null])),
                optional("scope", &Union(&[Text, Null])),
                optional(
                    "options",
                    &Union(&[
                        List(
                            &Strings(&["normal", "fast", "auto", "cold", "ultrafast"]),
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
        CanonicalConfigSetParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("session_id", &Union(&[Text, Null])),
                required("key", &Text),
                optional("value", &Any),
                optional("confirm_expensive_model", &Union(&[Boolean, Null])),
                optional("scope", &Union(&[Strings(&["session", "global"]), Null]))
            ],
            false
        )
    );
    wire_type!(
        CanonicalProfileRow,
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
                    &Union(&[Named(&profiles::ProfileCanonicalSession::MODEL), Null])
                ),
                optional(
                    "worker_session",
                    &Union(&[Named(&profiles::ProfileWorkerSession::MODEL), Null])
                ),
                optional(
                    "canonical_session",
                    &Union(&[Named(&profiles::ProfileCanonicalSession::MODEL), Null])
                ),
                optional("ui_meta_revisions", &Map(&Integer, usize::MAX)),
                optional("ui_meta", &Union(&[Map(&Any, usize::MAX), Null])),
                optional("has_avatar", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        CanonicalProfilesParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("include_sessions", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        CanonicalProfilesResult,
        Object(
            &[
                required(
                    "profiles",
                    &List(&Named(&CanonicalProfileRow::MODEL), usize::MAX)
                ),
                optional("bot_mode_protocol", &Boolean),
                optional("install_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalRoomApproveParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("member_id", &Text),
                required("task_id", &Text),
                required("execution_generation", &Integer),
                required("choice", &Strings(&["once", "deny"])),
                required("request_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        CanonicalRoomAttemptParams,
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
        CanonicalRoomCreateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("name", &Text),
                required(
                    "members",
                    &List(
                        &Named(&groups_bot_relay::RoomMemberInput::MODEL),
                        usize::MAX
                    )
                )
            ],
            false
        )
    );
}
