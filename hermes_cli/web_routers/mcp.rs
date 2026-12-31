use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/mcp/servers", "list_mcp_servers").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("POST", "/api/mcp/servers", "add_mcp_server")
        .body("MCPServerCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/mcp/servers", "replace_mcp_servers")
        .body("MCPServersReplace", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/mcp/servers/{name:path}",
        "remove_mcp_server",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/test",
        "test_mcp_server",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("refresh", Kind::Bool, false),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/auth",
        "auth_mcp_server",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/servers/{name:path}/auth",
        "mcp_server_sign_in",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/sign-out",
        "sign_out_mcp_server",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/oauth/flows/{flow_id}",
        "mcp_oauth_flow_status",
    )
    .params(&[
        Param::new("flow_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/mcp/oauth/flows/{flow_id}",
        "cancel_mcp_oauth_flow",
    )
    .params(&[
        Param::new("flow_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/oauth/callback/{server_name:path}",
        "mcp_oauth_callback",
    )
    .params(&[
        Param::new("server_name", Kind::Str, true),
        Param::new("code", Kind::Str, false),
        Param::new("state", Kind::Str, false),
        Param::new("error", Kind::Str, false),
        Param::new("iss", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/mcp/servers/{name:path}/enabled",
        "set_mcp_server_enabled",
    )
    .body("MCPEnabledToggle", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/mcp/servers/{name:path}/tools",
        "set_mcp_server_tools",
    )
    .body("MCPServerToolsUpdate", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/mcp/catalog", "list_removed_catalog"),
    Route::new(
        "POST",
        "/api/mcp/catalog/install",
        "install_removed_catalog_entry",
    ),
];
