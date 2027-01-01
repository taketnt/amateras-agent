use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/tools/toolsets", "get_toolsets")
        .router("tools")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/tools/toolsets/{name}", "toggle_toolset")
        .router("tools")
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
    .router("tools")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/tools/toolsets/{name}/models",
        "get_toolset_models",
    )
    .router("tools")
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
    .router("tools")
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
    .router("tools")
    .body("ToolsetProviderSelect", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("PUT", "/api/tools/toolsets/{name}/env", "save_toolset_env")
        .router("tools")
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
    .router("tools")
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
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "PUT",
        "/api/tools/terminal/backend",
        "select_terminal_backend",
    )
    .router("tools")
    .body("TerminalBackendSelect", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/tools/browser/real-profile",
        "get_browser_real_profile",
    )
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/tools/computer-use/status",
        "get_computer_use_status",
    )
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/tools/computer-use/permissions/grant",
        "grant_computer_use_permissions",
    )
    .router("tools")
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    SectionCfg {
        model,
    }
    Config {
        terminal,
    }
    TerminalCfg {
        backend,
    }
}

pub fn lookup_model_catalog_toolsets(key: &str) -> Option<&'static str> {
    match key {
        "image_gen" => Some("image_gen"),
        "video_gen" => Some("video_gen"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        stt || {},
    }
    Meta {
        price => "",
        speed => "",
        strengths => "",
    }
    ProviderRow {
        image_gen_plugin_name,
        imagegen_backend,
        video_gen_plugin_name,
    }
    Section {
        enabled => true,
    }
    TerminalCfg {
        backend || "local",
    }
}

crate::native::inputs::required! {
    Backend {
        catalog_fn,
    }
    Prov {
        alt_env_vars,
        name,
        web_backend,
    }
    Row {
        name,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ProviderRow {
        image_gen_plugin_name_or_imagegen_backend ["image_gen_plugin_name", "imagegen_backend"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        terminal,
    }
    Prov {
        alt_env_vars,
        env_vars => [],
        post_setup,
        web_backend,
        web_tier,
    }
    SectionCfg {
        model,
    }
    Selected {
        browser_engine,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_active_extract_backend ["active_extract_backend"],
        set_active_search_backend ["active_search_backend"],
        set_selection_keys ["selection_keys"],
        set_stt_auto_provider ["stt_auto_provider"],
    }
    Response {
        set_capability ["capability"],
        set_feature ["feature"],
    }
    Result {
        set_key ["key"],
    }
    Row {
        set_alt_env_vars ["alt_env_vars"],
        set_capabilities ["capabilities"],
        set_web_backend ["web_backend"],
    }
}

crate::native::inputs::checks! {
    Prov {
        has_alt_env_vars ["alt_env_vars"] truthy,
    }
    Selected {
        has_browser_engine ["browser_engine"] truthy,
    }
}

crate::native::inputs::normalized! {
    TerminalCfg {
        backend_strip_lower ["backend"] trim_lower true true => "local",
    }
}
