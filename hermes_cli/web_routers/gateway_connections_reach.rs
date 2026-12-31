use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/gateway-connections/{connection_id}/oauth",
        "oauth_status",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/oauth/start",
        "oauth_start",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .body("dict", false)
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/oauth/complete",
        "oauth_complete",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .body("dict", true)
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "DELETE",
        "/api/gateway-connections/{connection_id}/oauth",
        "oauth_sign_out",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "GET",
        "/webapp/gateway-connections/oauth/callback",
        "oauth_callback",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .params(&[
        Param::new("code", Kind::Str, false).fallback(""),
        Param::new("state", Kind::Str, false).fallback(""),
        Param::new("error", Kind::Str, false).fallback(""),
        Param::new("error_description", Kind::Str, false).fallback(""),
    ]),
    Route::new(
        "GET",
        "/api/gateway-connections/{connection_id}/ssh",
        "ssh_status",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/ssh",
        "ssh_connect",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "DELETE",
        "/api/gateway-connections/{connection_id}/ssh",
        "ssh_disconnect",
    )
    .router("gateway_connections_reach")
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
];

crate::native::inputs::fields! {
    Body {
        provider || "",
        url || "",
    }
}
