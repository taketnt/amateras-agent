#[derive(serde::Serialize, Default)]
pub struct ClientHello {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<super::liveness::ClientCapabilities>,
    pub watermarks: std::collections::BTreeMap<String, u64>,
    pub session_epochs: std::collections::BTreeMap<String, String>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::canonical_sessions::wire as canonical_sessions;
    use crate::contracts::liveness::wire as liveness;
    use crate::contracts::sessions::wire as sessions;
    wire_type!(
        ClientHelloParams,
        Object(
            &[
                optional(
                    "capabilities",
                    &Union(&[Named(&liveness::ClientCapabilitiesParams::MODEL), Null])
                ),
                optional("replay_epoch", &Union(&[Text, Null])),
                optional("watermarks", &Map(&Integer, 256)),
                optional("session_epochs", &Map(&Text, 256)),
                optional("session_profiles", &Map(&Text, 256)),
                optional("replay_budget_bytes", &Union(&[NonNegativeInteger, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionReplaySnapshot,
        Object(
            &[
                required(
                    "events",
                    &List(
                        &Named(&canonical_sessions::CanonicalReplayEvent::MODEL),
                        usize::MAX
                    )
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
                ),
                required("session_id", &Text),
                optional("error", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        SessionResumedResult,
        Object(
            &[
                required(
                    "capabilities_result",
                    &Named(&liveness::ClientCapabilitiesResult::MODEL)
                ),
                optional("skin_etag", &Text),
                optional(
                    "per_session_replay",
                    &List(&Named(&SessionReplaySnapshot::MODEL), usize::MAX)
                ),
                optional(
                    "open_requests",
                    &List(&Named(&sessions::OpenRequestEntry::MODEL), usize::MAX)
                )
            ],
            false
        )
    );
}
