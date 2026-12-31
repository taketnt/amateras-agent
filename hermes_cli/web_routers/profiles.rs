use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const SESSIONS_ROUTER: &[Route] = &[
    Route::new("GET", "/api/profiles/sessions", "get_profiles_sessions").params(&[
        Param::new("limit", Kind::Int, false).range(0, 500),
        Param::new("offset", Kind::Int, false).range(0, i64::MAX),
        Param::new("min_messages", Kind::Int, false),
        Param::new("archived", Kind::Str, false),
        Param::new("order", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
        Param::new("source", Kind::Str, false),
        Param::new("sources", Kind::Str, false),
        Param::new("exclude_sources", Kind::Str, false),
        Param::new("full", Kind::Bool, false),
        Param::new("search", Kind::Str, false),
        Param::new("active_before", Kind::Float, false),
        Param::new("max_messages", Kind::Int, false).range(0, i64::MAX),
        Param::new("exclude_pinned", Kind::Bool, false),
    ]),
    Route::new(
        "GET",
        "/api/profiles/sessions/sidebar",
        "get_profiles_sessions_sidebar",
    )
    .params(&[
        Param::new("recents_profile", Kind::Str, false),
        Param::new("recents_limit", Kind::Int, false),
        Param::new("recents_exclude", Kind::Str, false),
        Param::new("cron_limit", Kind::Int, false),
        Param::new("messaging_limit", Kind::Int, false),
        Param::new("messaging_exclude", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/profiles/projects/tree",
        "get_profiles_projects_tree",
    )
    .params(&[
        Param::new("preview_limit", Kind::Int, false),
        Param::new("session_limit", Kind::Int, false),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/profiles/sessions/pull-requests",
        "post_profiles_sessions_pull_requests",
    )
    .body("SessionPrScanBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];
pub const ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/profiles", "list_profiles_endpoint"),
        Route::new("POST", "/api/profiles", "create_profile_endpoint").body("ProfileCreate", true),
        Route::new("GET", "/api/profiles/active", "get_active_profile_endpoint"),
        Route::new(
            "POST",
            "/api/profiles/active",
            "set_active_profile_endpoint",
        )
        .body("ProfileActiveUpdate", true),
        Route::new(
            "GET",
            "/api/profiles/{name}/setup-command",
            "get_profile_setup_command",
        )
        .params(&[Param::new("name", Kind::Str, true)]),
        Route::new(
            "POST",
            "/api/profiles/{name}/open-terminal",
            "open_profile_terminal_endpoint",
        )
        .params(&[Param::new("name", Kind::Str, true)]),
        Route::new("PATCH", "/api/profiles/{name}", "rename_profile_endpoint")
            .body("ProfileRename", true)
            .params(&[Param::new("name", Kind::Str, true)]),
        Route::new("DELETE", "/api/profiles/{name}", "delete_profile_endpoint")
            .params(&[Param::new("name", Kind::Str, true)]),
        Route::new("GET", "/api/profiles/{name}/soul", "get_profile_soul").params(&[Param::new(
            "name",
            Kind::Str,
            true,
        )]),
        Route::new("PUT", "/api/profiles/{name}/soul", "update_profile_soul")
            .body("ProfileSoulUpdate", true)
            .params(&[Param::new("name", Kind::Str, true)]),
        Route::new(
            "PUT",
            "/api/profiles/{name}/description",
            "update_profile_description_endpoint",
        )
        .body("ProfileDescriptionUpdate", true)
        .params(&[Param::new("name", Kind::Str, true)]),
        Route::new(
            "PUT",
            "/api/profiles/{name}/model",
            "update_profile_model_endpoint",
        )
        .body("ProfileModelUpdate", true)
        .params(&[Param::new("name", Kind::Str, true)]),
        Route::new(
            "POST",
            "/api/profiles/{name}/describe-auto",
            "describe_profile_auto_endpoint",
        )
        .body("ProfileDescribeAuto", true)
        .params(&[Param::new("name", Kind::Str, true)]),
        Route::new(
            "POST",
            "/api/profiles/{name}/export",
            "export_profile_endpoint",
        )
        .body("ProfileExport", true)
        .params(&[Param::new("name", Kind::Str, true)]),
        Route::new(
            "POST",
            "/api/profiles/{name}/export/download",
            "download_profile_export_endpoint",
        )
        .body("ProfileExport", false)
        .params(&[Param::new("name", Kind::Str, true)]),
        Route::new("POST", "/api/profiles/import", "import_profile_endpoint")
            .body("ProfileImport", true),
        Route::new(
            "GET",
            "/api/profiles/{name}/desktop-overlay",
            "get_profile_desktop_overlay",
        )
        .params(&[Param::new("name", Kind::Str, true)]),
    ];
