use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const SESSIONS_ROUTER: &[Route] = &[
    Route::new("GET", "/api/profiles/sessions", "get_profiles_sessions")
        .router("profiles")
        .params(&[
            Param::new("limit", Kind::Int, false)
                .fallback("20")
                .range(0, 500),
            Param::new("offset", Kind::Int, false)
                .fallback("0")
                .range(0, i64::MAX),
            Param::new("min_messages", Kind::Int, false).fallback("0"),
            Param::new("archived", Kind::Str, false).fallback("exclude"),
            Param::new("order", Kind::Str, false).fallback("recent"),
            Param::new("profile", Kind::Str, false),
            Param::new("source", Kind::Str, false),
            Param::new("sources", Kind::Str, false),
            Param::new("exclude_sources", Kind::Str, false),
            Param::new("full", Kind::Bool, false).fallback("false"),
            Param::new("search", Kind::Str, false),
            Param::new("active_before", Kind::Float, false),
            Param::new("max_messages", Kind::Int, false).range(0, i64::MAX),
            Param::new("exclude_pinned", Kind::Bool, false).fallback("false"),
        ]),
    Route::new(
        "GET",
        "/api/profiles/sessions/sidebar",
        "get_profiles_sessions_sidebar",
    )
    .router("profiles")
    .params(&[
        Param::new("recents_profile", Kind::Str, false),
        Param::new("recents_limit", Kind::Int, false).fallback("20"),
        Param::new("recents_exclude", Kind::Str, false),
        Param::new("cron_limit", Kind::Int, false).fallback("50"),
        Param::new("messaging_limit", Kind::Int, false).fallback("100"),
        Param::new("messaging_exclude", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/profiles/projects/tree",
        "get_profiles_projects_tree",
    )
    .router("profiles")
    .params(&[
        Param::new("preview_limit", Kind::Int, false).fallback("3"),
        Param::new("session_limit", Kind::Int, false).fallback("2000"),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/profiles/sessions/pull-requests",
        "post_profiles_sessions_pull_requests",
    )
    .router("profiles")
    .body("SessionPrScanBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/profiles", "list_profiles_endpoint").router("profiles"),
    Route::new("POST", "/api/profiles", "create_profile_endpoint")
        .router("profiles")
        .body("ProfileCreate", true),
    Route::new("GET", "/api/profiles/active", "get_active_profile_endpoint").router("profiles"),
    Route::new(
        "POST",
        "/api/profiles/active",
        "set_active_profile_endpoint",
    )
    .router("profiles")
    .body("ProfileActiveUpdate", true),
    Route::new(
        "GET",
        "/api/profiles/{name}/setup-command",
        "get_profile_setup_command",
    )
    .router("profiles")
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/open-terminal",
        "open_profile_terminal_endpoint",
    )
    .router("profiles")
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("PATCH", "/api/profiles/{name}", "rename_profile_endpoint")
        .router("profiles")
        .body("ProfileRename", true)
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("DELETE", "/api/profiles/{name}", "delete_profile_endpoint")
        .router("profiles")
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("GET", "/api/profiles/{name}/soul", "get_profile_soul")
        .router("profiles")
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("PUT", "/api/profiles/{name}/soul", "update_profile_soul")
        .router("profiles")
        .body("ProfileSoulUpdate", true)
        .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "PUT",
        "/api/profiles/{name}/description",
        "update_profile_description_endpoint",
    )
    .router("profiles")
    .body("ProfileDescriptionUpdate", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "PUT",
        "/api/profiles/{name}/model",
        "update_profile_model_endpoint",
    )
    .router("profiles")
    .body("ProfileModelUpdate", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/describe-auto",
        "describe_profile_auto_endpoint",
    )
    .router("profiles")
    .body("ProfileDescribeAuto", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/export",
        "export_profile_endpoint",
    )
    .router("profiles")
    .body("ProfileExport", true)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/profiles/{name}/export/download",
        "download_profile_export_endpoint",
    )
    .router("profiles")
    .body("ProfileExport", false)
    .params(&[Param::new("name", Kind::Str, true)]),
    Route::new("POST", "/api/profiles/import", "import_profile_endpoint")
        .router("profiles")
        .body("ProfileImport", true),
    Route::new(
        "GET",
        "/api/profiles/{name}/desktop-overlay",
        "get_profile_desktop_overlay",
    )
    .router("profiles")
    .params(&[Param::new("name", Kind::Str, true)]),
];

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ListRowFilter {
        archived: String,
        search: String => "",
        active_before: Option<f64> => null,
        max_messages: Option<i64> => null,
        exclude_pinned: bool => false,
        owner: serde_json::Value => null,
    }
}

crate::native::patterns::compiled!(
    PR_URL_PATTERN,
    r#"^https://github\.com/[\w.-]+/[\w.-]+/pull/(\d+)/?$"#
);

crate::native::inputs::fields! {
    Arguments {
        exclude_pinned,
        profile,
        recents_profile,
    }
}

pub const SIDEBAR_CACHE_TTL_SECONDS: f64 = 5.0;
pub const SIDEBAR_CACHE_MAX_ENTRIES: usize = 32;
pub const SIDEBAR_PROFILE_CACHE_MAX_ENTRIES: usize = 512;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        is_auto ["isAuto"],
        last_active ["lastActive"] || 0,
        preview_sessions ["previewSessions"] || [],
        repos || [],
        session_count ["sessionCount"] || 0,
    }
}

crate::native::inputs::required! {
    Cap {
        cron,
        messaging,
        recents,
    }
    Entry {
        id,
    }
    Err {
        profile,
    }
    Existing {
        sessions,
    }
    Project {
        id,
    }
    Row {
        id,
    }
    Slices {
        recents,
        usage,
    }
    Tree {
        projects,
        scoped_session_ids,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Existing {
        session_count ["sessionCount"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        last_active_or_started_at ["last_active", "started_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        session_count ["sessionCount"] || 0,
        sessions || [],
    }
    Err {
        error => "",
        profile,
    }
    Lane {
        sessions || [],
    }
    Project {
        is_auto ["isAuto"],
        last_active ["lastActive"] || 0,
        path,
        preview_sessions ["previewSessions"] || [],
        repos || [],
    }
    Result {
        errors,
    }
    Row {
        archived,
        bot_title || "",
        display_name || "",
        id || "",
        last_active,
        message_count || 0,
        name,
        pinned,
        preview || "",
        started_at || 0,
        title || "",
    }
}

crate::native::inputs::assign! {
    Body {
        set_profiles_failed ["profiles_failed"],
    }
    Existing {
        set_last_active ["lastActive"],
        set_preview_sessions ["previewSessions"],
        set_repos ["repos"],
        set_session_count ["sessionCount"],
    }
    Project {
        set_merge_key ["mergeKey"],
    }
    Row {
        set_display_name ["display_name"],
        set_display_name_from_machine ["display_name_from_machine"] => true,
    }
    Session {
        set_is_default_profile ["is_default_profile"],
        set_profile ["profile"],
    }
}

crate::native::inputs::checks! {
    Existing {
        has_is_auto ["isAuto"] truthy,
    }
    Project {
        has_is_auto ["isAuto"] truthy,
    }
    Row {
        has_pinned ["pinned"] truthy,
        name_is_default ["name"] eq => "default",
    }
}

crate::native::inputs::normalized! {
    Row {
        bot_title_strip ["bot_title"] trim false true => "",
        display_name_strip ["display_name"] trim false true => "",
    }
}
