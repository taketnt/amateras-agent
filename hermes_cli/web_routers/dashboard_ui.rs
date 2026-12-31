use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/dashboard/themes", "get_dashboard_themes").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/dashboard/theme", "set_dashboard_theme")
        .body("ThemeSetBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/dashboard/font", "get_dashboard_font").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/dashboard/font", "set_dashboard_font")
        .body("FontSetBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/dashboard/plugins", "get_dashboard_plugins").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new(
        "GET",
        "/api/dashboard/plugins/rescan",
        "rescan_dashboard_plugins",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/dashboard/plugins/hub", "get_plugins_hub").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new(
        "GET",
        "/api/dashboard/plugins/catalog",
        "get_plugins_catalog",
    ),
    Route::new(
        "POST",
        "/api/dashboard/agent-plugins/install",
        "post_agent_plugin_install",
    )
    .body("_AgentPluginInstallBody", true),
    Route::new(
        "POST",
        "/api/dashboard/agent-plugins/update-all",
        "post_agent_plugins_update_all",
    ),
    Route::new(
        "POST",
        "/api/dashboard/agent-plugins/{name:path}/enable",
        "post_agent_plugin_enable",
    )
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/dashboard/agent-plugins/{name:path}/disable",
        "post_agent_plugin_disable",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("force", Kind::Bool, false),
    ]),
    Route::new(
        "POST",
        "/api/dashboard/agent-plugins/{name:path}/update",
        "post_agent_plugin_update",
    )
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "DELETE",
        "/api/dashboard/agent-plugins/{name:path}",
        "delete_agent_plugin",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("force", Kind::Bool, false),
    ]),
    Route::new(
        "POST",
        "/api/dashboard/agent-plugins/activate",
        "post_agent_plugin_activate",
    ),
    Route::new(
        "PUT",
        "/api/dashboard/plugin-providers",
        "put_plugin_providers",
    )
    .body("_PluginProvidersPutBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/dashboard/plugins/{name:path}/visibility",
        "post_plugin_visibility",
    )
    .body("_PluginVisibilityBody", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/dashboard-plugins/@{profile}/{plugin_name}/{file_path:path}",
        "serve_profile_plugin_asset",
    )
    .params(&[
        Param::new("profile", Kind::Str, true),
        Param::new("plugin_name", Kind::Str, true),
        Param::new("file_path", Kind::Str, true),
    ]),
    Route::new(
        "GET",
        "/dashboard-plugins/{plugin_name}/{file_path:path}",
        "serve_plugin_asset",
    )
    .params(&[
        Param::new("plugin_name", Kind::Str, true),
        Param::new("file_path", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
];
