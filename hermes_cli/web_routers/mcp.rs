use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/mcp/servers", "list_mcp_servers")
        .router("mcp")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/mcp/servers", "add_mcp_server")
        .router("mcp")
        .body("MCPServerCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/mcp/servers", "replace_mcp_servers")
        .router("mcp")
        .body("MCPServersReplace", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/mcp/servers/{name:path}",
        "remove_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/test",
        "test_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("refresh", Kind::Bool, false).fallback("false"),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/auth",
        "auth_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/servers/{name:path}/auth",
        "mcp_server_sign_in",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/sign-out",
        "sign_out_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/oauth/flows/{flow_id}",
        "mcp_oauth_flow_status",
    )
    .router("mcp")
    .params(&[
        Param::new("flow_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/mcp/oauth/flows/{flow_id}",
        "cancel_mcp_oauth_flow",
    )
    .router("mcp")
    .params(&[
        Param::new("flow_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/oauth/callback/{server_name:path}",
        "mcp_oauth_callback",
    )
    .router("mcp")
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
    .router("mcp")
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
    .router("mcp")
    .body("MCPServerToolsUpdate", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/mcp/catalog", "list_removed_catalog").router("mcp"),
    Route::new(
        "POST",
        "/api/mcp/catalog/install",
        "install_removed_catalog_entry",
    )
    .router("mcp"),
];

crate::hermes_cli::config::readers! {
    ServerConfig {
        url,
    }
    Cfg {
        url,
        headers,
        auth,
        oauth_redirect_uri ["oauth", "redirect_uri"],
    }
}

crate::native::inputs::required! {
    Result {
        ok,
        prompts,
        resources,
        tools,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        url,
    }
    Result {
        error => "",
        prompts,
        resources,
    }
    ServerConfig {
        url,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_prompts ["prompts"],
        set_resources ["resources"],
    }
    Snapshot {
        set_tools ["tools"],
    }
}

crate::native::inputs::checks! {
    Cfg {
        has_url ["url"] truthy,
    }
    Result {
        prompts_is_not_null ["prompts"] ne => null,
        resources_is_not_null ["resources"] ne => null,
    }
}
