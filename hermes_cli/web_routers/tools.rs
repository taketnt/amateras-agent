use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/tools/toolsets", "get_toolsets").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/tools/toolsets/{name}", "toggle_toolset")
        .body("ToolsetToggle", true)
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "GET",
        "/api/tools/toolsets/{name}/config",
        "get_toolset_config",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/tools/toolsets/{name}/models",
        "get_toolset_models",
    )
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("provider", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/tools/toolsets/{name}/model",
        "select_toolset_model",
    )
    .body("ToolsetModelSelect", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/tools/toolsets/{name}/provider",
        "select_toolset_provider",
    )
    .body("ToolsetProviderSelect", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("PUT", "/api/tools/toolsets/{name}/env", "save_toolset_env")
        .body("ToolsetEnvUpdate", true)
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new(
        "POST",
        "/api/tools/toolsets/{name}/post-setup",
        "run_toolset_post_setup",
    )
    .body("ToolsetPostSetup", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/tools/terminal/backends",
        "get_terminal_backends",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "PUT",
        "/api/tools/terminal/backend",
        "select_terminal_backend",
    )
    .body("TerminalBackendSelect", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/tools/browser/real-profile",
        "get_browser_real_profile",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/tools/computer-use/status",
        "get_computer_use_status",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/tools/computer-use/permissions/grant",
        "grant_computer_use_permissions",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
];
