use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const HUB_ROUTER: &[Route] =
    &[
        Route::new("POST", "/api/skills/hub/install", "install_skill_hub")
            .body("SkillInstallRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/skills/hub/uninstall", "uninstall_skill_hub")
            .body("SkillUninstallRequest", true)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("POST", "/api/skills/hub/update", "update_skills_hub")
            .body("SkillsUpdateRequest", false)
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/skills/hub/updates", "list_skill_hub_updates")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/skills/hub/official", "list_official_skills")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/skills/hub/sources", "list_skills_hub_sources")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new("GET", "/api/skills/hub/search", "search_skills_hub").params(&[
            Param::new("q", Kind::Str, false),
            Param::new("source", Kind::Str, false),
            Param::new("limit", Kind::Int, false),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new("GET", "/api/skills/hub/preview", "preview_skill_hub").params(&[
            Param::new("identifier", Kind::Str, false),
            Param::new("profile", Kind::Str, false),
        ]),
        Route::new("GET", "/api/skills/hub/scan", "scan_skill_hub").params(&[
            Param::new("identifier", Kind::Str, false),
            Param::new("profile", Kind::Str, false),
        ]),
    ];
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/skills", "get_skills").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/skills/lock", "lock_skill")
        .body("SkillLock", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/toggle", "toggle_skill")
        .body("SkillToggle", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/skills/content", "get_skill_content").params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("path", Kind::Str, false),
    ]),
    Route::new("POST", "/api/skills", "create_skill")
        .body("SkillCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/skills/content", "update_skill_content")
        .body("SkillContentUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];
