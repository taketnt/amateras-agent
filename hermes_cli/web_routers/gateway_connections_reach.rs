use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/gateway-connections/{connection_id}/oauth",
        "oauth_status",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/oauth/start",
        "oauth_start",
    )
    .surface("gateway_connections")
    .body("dict", false)
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/oauth/complete",
        "oauth_complete",
    )
    .surface("gateway_connections")
    .body("dict", true)
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "DELETE",
        "/api/gateway-connections/{connection_id}/oauth",
        "oauth_sign_out",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "GET",
        "/webapp/gateway-connections/oauth/callback",
        "oauth_callback",
    )
    .surface("gateway_connections")
    .params(&[
        Param::new("code", Kind::Str, false),
        Param::new("state", Kind::Str, false),
        Param::new("error", Kind::Str, false),
        Param::new("error_description", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/gateway-connections/{connection_id}/ssh",
        "ssh_status",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/ssh",
        "ssh_connect",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "DELETE",
        "/api/gateway-connections/{connection_id}/ssh",
        "ssh_disconnect",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
];
