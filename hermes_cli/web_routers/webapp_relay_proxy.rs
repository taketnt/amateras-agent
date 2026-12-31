use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/relay/{connection_id}/{path:path}",
        "relay_http",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
    Route::new(
        "POST",
        "/api/relay/{connection_id}/{path:path}",
        "relay_http",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
    Route::new(
        "PUT",
        "/api/relay/{connection_id}/{path:path}",
        "relay_http",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
    Route::new(
        "PATCH",
        "/api/relay/{connection_id}/{path:path}",
        "relay_http",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
    Route::new(
        "DELETE",
        "/api/relay/{connection_id}/{path:path}",
        "relay_http",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
    Route::new(
        "HEAD",
        "/api/relay/{connection_id}/{path:path}",
        "relay_http",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
    Route::new(
        "OPTIONS",
        "/api/relay/{connection_id}/{path:path}",
        "relay_http",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
    Route::new(
        "WEBSOCKET",
        "/api/relay/{connection_id}/{path:path}",
        "relay_ws",
    )
    .router("webapp_relay_proxy")
    .surface("gateway_connections")
    .params(&[
        Param::new("connection_id", Kind::Str, true),
        Param::new("path", Kind::Str, true),
    ]),
];
