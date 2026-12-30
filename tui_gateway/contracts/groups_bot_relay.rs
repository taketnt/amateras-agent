#[derive(serde::Deserialize)]
pub struct RoomActor {
    pub kind: String,
    pub id: String,
    pub profile: Option<String>,
    pub display_name: Option<String>,
    pub connection_id: Option<String>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::server_requests::wire as server_requests;
    wire_type!(
        BotDeliveryListParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        BotDeliveryListResult,
        Object(
            &[
                required("sender", &Text),
                required(
                    "deliveries",
                    &List(&Named(&BotDeliveryRow::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        BotDeliveryRow,
        Object(
            &[
                required("delivery_id", &Text),
                required("target", &Text),
                required("target_handle", &Text),
                required("state", &Named(&BotDeliveryState::MODEL)),
                required("since", &Number),
                required("preview", &Text),
                optional("waiting_on", &Union(&[Text, Null])),
                optional("reason", &Union(&[Text, Null])),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        BotDeliveryState,
        Strings(&["queued", "claimed", "working", "waiting_on_you", "failed"])
    );
    wire_type!(
        BotRelayDeliverParams,
        Object(
            &[
                required("id", &Text),
                required("profile", &Text),
                required("message", &Text),
                optional("from_profile", &Union(&[Text, Null])),
                optional("from_handle", &Union(&[Text, Null])),
                optional("from_connection", &Union(&[Text, Null]))
            ],
            false
        )
    );
    fn admission_or_refusal(v: &serde_json::Value) -> Option<&'static str> {
        let refused = v["refused"] == true;
        (v["admission_id"].is_null() != refused || (refused && v["status"] != "failed"))
            .then_some("")
    }
    wire_type!(
        BotRelayDeliverResult,
        Object(
            &[
                required("status", &Text),
                required("delivery_id", &Text),
                required("profile_home", &Text),
                required("session_id", &Text),
                optional("admission_id", &Union(&[Text, Null])),
                optional("refused", &Union(&[LiteralBool(true), Null])),
                required("message", &Text),
                optional("reply", &Union(&[Text, Null])),
                optional("retry_admission_id", &Union(&[Text, Null])),
                optional("error", &Union(&[Text, Null])),
                optional("reason", &Union(&[Text, Null])),
                optional(
                    "target_state",
                    &Union(&[
                        Strings(&[
                            "idle",
                            "working",
                            "waiting_approval",
                            "waiting_clarify",
                            "paused"
                        ]),
                        Null
                    ])
                )
            ],
            false
        ),
        Some(admission_or_refusal)
    );
    wire_type!(
        BotRelayOutboxDrainParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("desktop", &Union(&[HexId, Null]))
            ],
            false
        )
    );
    wire_type!(
        BotRelayOutboxDrainResult,
        Object(
            &[required(
                "envelopes",
                &List(&Named(&RelayEnvelope::MODEL), usize::MAX)
            )],
            false
        )
    );
    wire_type!(
        BotRelayReplyParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("id", &Text),
                optional("reply", &Union(&[Text, Null])),
                optional("error", &Union(&[Text, Null])),
                optional("reason", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        BotRelayRosterSyncParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional(
                    "agents",
                    &Union(&[List(&Named(&RelayAgentRow::MODEL), usize::MAX), Null])
                ),
                optional("desktop", &Union(&[HexId, Null]))
            ],
            false
        )
    );
    wire_type!(
        BotRelayRosterSyncResult,
        Object(&[required("count", &Integer)], false)
    );
    wire_type!(
        GroupsApproveParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("member_id", &Text),
                required("task_id", &Text),
                required("execution_generation", &Integer),
                required("choice", &Named(&server_requests::ApprovalChoice::MODEL)),
                required("request_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsApproveResult,
        Object(
            &[
                optional("approved", &Boolean),
                required("result", &Map(&Any, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        GroupsCapabilitiesParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        GroupsCapabilitiesResult,
        Object(
            &[
                required("protocol_version", &Integer),
                required("driver", &Boolean),
                required("persistent_process", &Boolean),
                required("authority_gateway_id", &Text),
                required("room_link", &Named(&RoomLinkStatus::MODEL)),
                required("features", &List(&Text, usize::MAX)),
                required("methods", &List(&Text, usize::MAX)),
                required("max_log_limit", &Integer),
                optional(
                    "seatable_profiles",
                    &Union(&[List(&Text, usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        GroupsContextParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("event_id", &Text),
                required("purpose", &Text),
                required("notes", &Text),
                optional(
                    "routing",
                    &Union(&[Strings(&["everyone", "lead", "auto"]), Null])
                ),
                optional("lead_member_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsContextResult,
        Object(
            &[
                required("context", &Named(&RoomContext::MODEL)),
                required("event", &Named(&RoomEvent::MODEL))
            ],
            false
        )
    );
    wire_type!(
        GroupsContinueParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("discussion_event_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsContinueResult,
        Object(
            &[
                optional("continued", &Boolean),
                required("event", &Named(&RoomEvent::MODEL))
            ],
            false
        )
    );
    wire_type!(
        GroupsCreateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("name", &Text),
                required(
                    "members",
                    &List(&Named(&RoomMemberInput::MODEL), usize::MAX)
                ),
                optional("authority_gateway_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsCreateResult,
        Object(&[required("room", &Named(&Room::MODEL))], false)
    );
    wire_type!(
        GroupsDemoteParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("observed_gateway_id", &Text),
                required("observed_epoch", &Integer)
            ],
            false
        )
    );
    wire_type!(
        GroupsDemoteResult,
        Object(
            &[
                required("room_id", &Text),
                required("authority_gateway_id", &Text),
                required("authority_epoch", &Integer),
                required("idempotent", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        GroupsDisbandParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                optional("cancel_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsDisbandResult,
        Object(
            &[required("tombstone", &Named(&RoomTombstone::MODEL))],
            false
        )
    );
    wire_type!(
        GroupsListParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("include_disbanded", &Union(&[Boolean, Null])),
                optional("limit", &Union(&[Integer, Null])),
                optional("offset", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsListResult,
        Object(
            &[
                required("rooms", &List(&Named(&Room::MODEL), usize::MAX)),
                optional("next_offset", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsLogParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                optional("since_seq", &Union(&[Integer, Null])),
                optional("limit", &Union(&[Integer, Null])),
                optional("include_disbanded", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsLogResult,
        Object(
            &[
                required("events", &List(&Named(&RoomEvent::MODEL), usize::MAX)),
                required("cursor", &Integer),
                required("latest_seq", &Integer),
                required("has_more", &Boolean),
                required("authority", &Named(&RoomAuthority::MODEL))
            ],
            false
        )
    );
    wire_type!(
        GroupsMembersUpdateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("event_id", &Text),
                required("expected_revision", &Integer),
                required(
                    "members",
                    &List(&Named(&RoomMemberInput::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        GroupsPeerInviteParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("room_id", &Union(&[Text, Null])),
                optional("home_install_id", &Union(&[Text, Null])),
                optional("authority_gateway_id", &Union(&[Text, Null])),
                optional("authority_epoch", &Union(&[Integer, Null])),
                optional("member_id", &Union(&[Text, Null])),
                optional("grant_id", &Union(&[Text, Null])),
                optional("ttl_seconds", &Union(&[Number, Null])),
                optional("status_ttl_seconds", &Union(&[Number, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsPeerInviteResult,
        Object(
            &[
                required("grant", &Text),
                required("target_profile", &Text),
                required("catalog", &Named(&RoomLinkCatalog::MODEL)),
                required("endpoint", &Named(&RoomLinkEndpoint::MODEL))
            ],
            false
        )
    );
    wire_type!(
        GroupsPeerReachableParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("connection_ids", &List(&Text, usize::MAX)),
                optional(
                    "profiles",
                    &Union(&[Map(&List(&Text, usize::MAX), usize::MAX), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        GroupsPeerReachableResult,
        Map(&Named(&PeerMachine::MODEL), usize::MAX)
    );
    wire_type!(
        GroupsPeerRegisterParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("member_id", &Text),
                optional("target_url", &Union(&[Text, Null])),
                optional("connection_id", &Union(&[Text, Null])),
                required("target_profile", &Text),
                required("grant", &Text),
                required("catalog", &Map(&Any, usize::MAX)),
                optional("cancellation_scope_id", &Union(&[Text, Null])),
                optional("trace_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsPeerRegisterResult,
        Object(
            &[
                optional("registered", &Boolean),
                required("mode", &Text),
                required("transport_security", &Text),
                required("target_install_id", &Text),
                required("target_profile", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsPeerRevokeParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("grant", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsPeerRevokeResult,
        Object(&[optional("revoked", &Boolean)], false)
    );
    wire_type!(
        GroupsPeerSeatParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("member_id", &Text),
                required("connection_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsPromoteParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                optional("confirm", &Union(&[Boolean, Null])),
                optional("reason", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsPromoteResult,
        Object(
            &[
                required("room_id", &Text),
                required("authority_gateway_id", &Text),
                required("authority_epoch", &Integer),
                required("previous_gateway_id", &Text),
                required("previous_epoch", &Integer),
                required("claim_seq", &Integer),
                required("latest_seq", &Integer)
            ],
            false
        )
    );
    wire_type!(
        GroupsRenameParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("event_id", &Text),
                required("name", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsRenameResult,
        Object(&[required("room", &Named(&Room::MODEL))], false)
    );
    wire_type!(
        GroupsReplicaStateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        GroupsReplicaStateResult,
        Object(
            &[
                required("room_id", &Text),
                required("name", &Text),
                required("members", &List(&Named(&RoomMember::MODEL), usize::MAX)),
                required("authority", &Named(&RoomAuthority::MODEL)),
                required("last_seq", &Integer),
                required("latest_seq", &Integer),
                required("event_bytes", &Integer),
                required("created_at", &Number),
                required("updated_at", &Number)
            ],
            false
        )
    );
    wire_type!(
        GroupsReplicateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("room_name", &Text),
                required(
                    "members",
                    &List(&Named(&RoomMemberInput::MODEL), usize::MAX)
                ),
                required("page", &Map(&Any, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        GroupsReplicateResult,
        Object(
            &[
                required("room_id", &Text),
                required("stored_seq", &Integer),
                required("ingested", &Integer),
                required("authority", &Named(&RoomAuthority::MODEL)),
                required("caught_up", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        GroupsRetryParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                required("task_id", &Text),
                optional("member_id", &Union(&[Text, Null])),
                optional("execution_generation", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsRetryResult,
        Object(
            &[
                optional("retried", &Boolean),
                required("task", &Named(&RoomTaskReceipt::MODEL))
            ],
            false
        )
    );
    wire_type!(
        GroupsSendParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                optional("event_id", &Union(&[Text, Null])),
                required("payload", &Map(&Any, usize::MAX))
            ],
            false
        )
    );
    wire_type!(
        GroupsSendResult,
        Object(
            &[
                required("event", &Named(&RoomEvent::MODEL)),
                optional("client_event_id", &Union(&[Text, Null])),
                optional("accepted", &Boolean),
                optional("driver_started", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        GroupsStateParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                optional("include_disbanded", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsStateResult,
        Object(
            &[
                required("room", &Named(&Room::MODEL)),
                optional(
                    "driver_status",
                    &Union(&[Named(&RoomDriverStatus::MODEL), Null])
                ),
                optional("context", &Union(&[Named(&RoomContext::MODEL), Null])),
                optional("change_events", &Union(&[Boolean, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsStopParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                required("room_id", &Text),
                optional("cancel_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        GroupsStopResult,
        Object(&[required("cancelled", &Integer)], false)
    );
    wire_type!(
        PeerMachine,
        Object(
            &[
                required("ready", &Boolean),
                optional("reason", &Union(&[Text, Null])),
                optional("installation_id", &Union(&[Text, Null])),
                required(
                    "catalogs",
                    &Map(&Named(&RoomLinkCatalog::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        PeerRouteStatus,
        Object(
            &[
                required("room_id", &Text),
                required("member_id", &Text),
                required("status", &Text),
                optional("reason", &Union(&[Text, Null])),
                optional("connection_id", &Union(&[Text, Null])),
                optional("since", &Union(&[Number, Null])),
                optional("queued", &Union(&[Integer, Null]))
            ],
            false
        )
    );
    wire_type!(
        RelayAgentRow,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("handle", &Union(&[Text, Null])),
                optional("connection_id", &Union(&[Text, Null])),
                optional("connection_label", &Union(&[Text, Null])),
                optional("title", &Union(&[Text, Null])),
                optional("description", &Union(&[Text, Null])),
                optional("online", &Union(&[Boolean, Null])),
                optional("install", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(
        RelayEnvelope,
        Object(
            &[
                required("id", &Text),
                required("created_at", &Union(&[Integer, Number])),
                required("from_profile", &Text),
                required("from_handle", &Text),
                required("target_connection", &Text),
                required("target_profile", &Text),
                required("target_handle", &Text),
                required("message", &Text)
            ],
            true
        )
    );
    wire_type!(
        Room,
        Object(
            &[
                required("room_id", &Text),
                required("name", &Text),
                required("members", &List(&Named(&RoomMember::MODEL), usize::MAX)),
                required("authority_gateway_id", &Text),
                required("authority_epoch", &Integer),
                required("revision", &Integer),
                required("created_at", &Number),
                required("updated_at", &Number),
                optional("idempotent", &Boolean),
                optional("disbanded_at", &Union(&[Number, Null])),
                optional("latest_seq", &Union(&[Integer, Null])),
                optional("adopted", &Union(&[Boolean, Null])),
                optional("claim_event", &Union(&[Named(&RoomEvent::MODEL), Null])),
                optional("authority_claim", &Union(&[Named(&RoomEvent::MODEL), Null])),
                optional("event", &Union(&[Named(&RoomEvent::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        RoomActor,
        Object(
            &[
                required("kind", &Text),
                required("id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("display_name", &Union(&[Text, Null])),
                optional("connection_id", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RoomAuthority,
        Object(
            &[required("gateway_id", &Text), required("epoch", &Integer)],
            false
        )
    );
    wire_type!(
        RoomContext,
        Object(
            &[
                required("purpose", &Text),
                required("notes", &Text),
                optional("routing", &Strings(&["everyone", "lead", "auto"])),
                optional("lead_member_id", &Text)
            ],
            false
        )
    );
    wire_type!(
        RoomDriverStatus,
        Object(
            &[
                required("running", &Boolean),
                required("working", &Boolean),
                required("blocked", &Boolean),
                required("counts", &Map(&Integer, usize::MAX)),
                required("pending_actions", &List(&Map(&Any, usize::MAX), usize::MAX)),
                optional(
                    "member_activity",
                    &List(&Named(&RoomMemberActivity::MODEL), usize::MAX)
                ),
                optional("last_error", &Union(&[Text, Null])),
                optional("max_rounds", &Union(&[Integer, Null])),
                optional("max_continues", &Union(&[Integer, Null])),
                optional("routing_modes", &Union(&[List(&Text, usize::MAX), Null])),
                required(
                    "peer_routes",
                    &List(&Named(&PeerRouteStatus::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
    wire_type!(
        RoomEvent,
        Object(
            &[
                required("room_id", &Text),
                required("seq", &Integer),
                required("event_id", &Text),
                required("kind", &Text),
                required("actor", &Named(&RoomActor::MODEL)),
                optional("authority_epoch", &Union(&[Integer, Null])),
                required("payload", &Map(&Any, usize::MAX)),
                required("created_at", &Number),
                optional("idempotent", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        RoomExecutionPolicy,
        Object(
            &[
                required("version", &Integer),
                required("target_profile", &Text),
                required("enabled_toolsets", &List(&Text, usize::MAX)),
                required("approval_mode", &Text),
                required("max_iterations", &Integer),
                required("policy_digest", &Text)
            ],
            false
        )
    );
    wire_type!(
        RoomLinkCatalog,
        Object(
            &[
                required("installation_id", &Text),
                required("protocol_versions", &List(&Integer, usize::MAX)),
                required("link_modes", &List(&Text, usize::MAX)),
                required("persistent_process", &Boolean),
                required("text", &Boolean),
                required("attachments", &Boolean),
                required("execution_policy", &Named(&RoomExecutionPolicy::MODEL)),
                required("catalog_digest", &Text),
                optional("endpoint", &Union(&[Named(&RoomLinkEndpoint::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        RoomLinkEndpoint,
        Object(
            &[
                required("available", &Boolean),
                optional("url", &Union(&[Text, Null])),
                optional("transport_security", &Union(&[Text, Null])),
                optional("reason", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RoomLinkStatus,
        Object(
            &[
                required("enabled", &Boolean),
                optional("profile", &Union(&[Text, Null])),
                optional("catalog", &Union(&[Named(&RoomLinkCatalog::MODEL), Null])),
                optional("endpoint", &Union(&[Named(&RoomLinkEndpoint::MODEL), Null])),
                optional("reason", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        RoomMember,
        Object(
            &[
                optional("member_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null])),
                optional("handle", &Union(&[Text, Null])),
                optional("display_name", &Union(&[Text, Null])),
                optional("target", &Union(&[Map(&Any, usize::MAX), Null]))
            ],
            true
        )
    );
    wire_type!(
        RoomMemberActivity,
        Object(
            &[
                required("member_id", &Text),
                required("status", &Text),
                optional("thread_id", &Union(&[Text, Null])),
                optional("round_index", &Union(&[Integer, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("tool", &Union(&[Text, Null])),
                optional("progress_at", &Union(&[Number, Null]))
            ],
            false
        )
    );
    wire_type!(
        RoomMemberInput,
        Object(
            &[
                optional("member_id", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null])),
                optional("handle", &Union(&[Text, Null])),
                optional("display_name", &Union(&[Text, Null])),
                optional("target", &Union(&[Map(&Any, usize::MAX), Null]))
            ],
            true
        )
    );
    wire_type!(
        RoomTaskReceipt,
        Object(
            &[
                required("room_id", &Text),
                required("task_id", &Text),
                required("thread_id", &Text),
                required("turn_id", &Text),
                required("status", &Text),
                required("execution_generation", &Integer),
                required("cancel_generation", &Integer)
            ],
            false
        )
    );
    wire_type!(
        RoomTombstone,
        Object(
            &[
                required("room_id", &Text),
                required("disbanded_at", &Number),
                required("idempotent", &Boolean),
                optional("history_expired", &Union(&[Boolean, Null])),
                optional("event", &Union(&[Named(&RoomEvent::MODEL), Null]))
            ],
            false
        )
    );
}
