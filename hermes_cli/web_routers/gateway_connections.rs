use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/gateway-connections", "list_connections")
        .surface("gateway_connections"),
    Route::new("POST", "/api/gateway-connections", "save_connection")
        .surface("gateway_connections")
        .body("dict", true),
    Route::new(
        "DELETE",
        "/api/gateway-connections/{connection_id}",
        "remove_connection",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/launch-mode",
        "set_launch_mode",
    )
    .surface("gateway_connections")
    .body("dict", true),
    Route::new(
        "POST",
        "/api/gateway-connections/last-used",
        "set_last_used",
    )
    .surface("gateway_connections")
    .body("dict", true),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/primary",
        "set_primary",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/gateway-connections/{connection_id}/test",
        "test_connection",
    )
    .surface("gateway_connections")
    .params(&[Param::new("connection_id", Kind::Str, true)]),
];
