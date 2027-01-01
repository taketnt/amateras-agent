use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const HUB_ROUTER: &[Route] = &[
    Route::new("POST", "/api/skills/hub/install", "install_skill_hub")
        .router("skills")
        .body("SkillInstallRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/skills/hub/uninstall", "uninstall_skill_hub")
        .router("skills")
        .body("SkillUninstallRequest", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/skills/hub/update", "update_skills_hub")
        .router("skills")
        .body("SkillsUpdateRequest", false)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/updates", "list_skill_hub_updates")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/official", "list_official_skills")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/sources", "list_skills_hub_sources")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/hub/search", "search_skills_hub")
        .router("skills")
        .params(&[
            Param::new("q", Kind::Str, false).fallback(""),
            Param::new("source", Kind::Str, false).fallback("all"),
            Param::new("limit", Kind::Int, false).fallback("20"),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/skills/hub/preview", "preview_skill_hub")
        .router("skills")
        .params(&[
            Param::new("identifier", Kind::Str, false).fallback(""),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/skills/hub/scan", "scan_skill_hub")
        .router("skills")
        .params(&[
            Param::new("identifier", Kind::Str, false).fallback(""),
            Param::new("profile", Kind::Str, false),
        ]),
];
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/skills", "get_skills")
        .router("skills")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/lock", "lock_skill")
        .router("skills")
        .body("SkillLock", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/toggle", "toggle_skill")
        .router("skills")
        .body("SkillToggle", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/content", "get_skill_content")
        .router("skills")
        .params(&[
            Param::new("name", Kind::Str, true),
            Param::new("profile", Kind::Str, false),
            Param::new("path", Kind::Str, false),
        ]),
    Route::new("POST", "/api/skills", "create_skill")
        .router("skills")
        .body("SkillCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/content", "update_skill_content")
        .router("skills")
        .body("SkillContentUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::inputs::fields! {
    Payload {
        identifier || "",
    }
}

crate::native::inputs::required! {
    Entry {
        id,
        load_name,
        path,
        revoked,
    }
    Found {
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        load_name,
        name,
        relative_path,
        tier,
    }
    Result {
        success,
    }
    Row {
        status,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_available ["available"],
        set_rate_limited ["rate_limited"],
        set_searchable ["searchable"],
    }
    Payload {
        set_category ["category"],
        set_installed ["installed"],
    }
    Row {
        set_revoked ["revoked"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_load_name ["load_name"] truthy,
        has_revoked ["revoked"] truthy,
    }
    Result {
        has_success ["success"] truthy,
    }
    Row {
        status_is_update_available ["status"] eq => "update_available",
    }
}
