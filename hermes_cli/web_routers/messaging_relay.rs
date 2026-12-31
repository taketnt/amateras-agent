use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/messaging/relay", "get_relay_links").router("messaging_relay"),
    Route::new(
        "POST",
        "/api/messaging/relay/{platform}/link",
        "request_relay_link",
    )
    .router("messaging_relay")
    .params(&[Param::new("platform", Kind::Str, true)]),
    Route::new(
        "GET",
        "/api/messaging/relay/link/{code}",
        "get_relay_link_state",
    )
    .router("messaging_relay")
    .params(&[Param::new("code", Kind::Str, true)]),
    Route::new(
        "DELETE",
        "/api/messaging/relay/{platform}/accounts/{platform_user_id}",
        "unlink_relay_account",
    )
    .router("messaging_relay")
    .params(&[
        Param::new("platform", Kind::Str, true),
        Param::new("platform_user_id", Kind::Str, true),
    ]),
];

pub fn matches_not_ready(value: &str) -> bool {
    matches!(
        value,
        "relay_not_provisioned" | "connector_unreachable" | "connector_unavailable"
    )
}
