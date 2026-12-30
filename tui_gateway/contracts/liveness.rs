#[derive(serde::Serialize, Default)]
pub struct ClientCapabilities {
    pub server_requests: bool,
}
#[derive(serde::Deserialize)]
pub struct ClientCapabilitiesResult {
    pub server_requests: Vec<String>,
}

// Wire definitions for the supported gateway operations.
pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    use crate::contracts::common::wire as common;
    wire_type!(
        ClientActivityParams,
        Object(
            &[
                required("sessions", &List(&BoundedText(1, 256), 16)),
                required("idle_seconds", &NonNegative),
                required("basis", &Strings(&["system", "page"])),
                optional("can_alert", &Union(&[Boolean, Null])),
                optional("away", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        ClientCapabilitiesParams,
        Object(
            &[
                optional("server_requests", &Boolean),
                optional(
                    "client",
                    &Union(&[Named(&common::CanonicalClientIdentity::MODEL), Null])
                )
            ],
            false
        )
    );
    wire_type!(
        ClientCapabilitiesResult,
        Object(
            &[
                required("server_requests", &List(&Text, usize::MAX)),
                optional("declines_not_shown", &Boolean),
                optional("canonical_clarify_batch", &Boolean),
                optional("client_activity", &Boolean),
                optional("client_activity_connection", &Boolean),
                optional("project_sessions_paging", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        GatewayCapabilitiesResult,
        Object(
            &[
                required("per_session_exclusive_submit", &Boolean),
                optional("resumed_handshake", &Boolean)
            ],
            false
        )
    );
    wire_type!(PingParams, Object(&[], false));
    wire_type!(PingResult, Object(&[required("pong", &Boolean)], false));
}
