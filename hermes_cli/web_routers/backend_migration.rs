use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/gateway/migrate/backends/plan",
        "backend_migration_plan",
    )
    .router("backend_migration")
    .params(&[
        Param::new("address", Kind::Str, false),
        Param::new("keep_webapp_address", Kind::Bool, false).fallback("false"),
        Param::new("force_interrupt", Kind::Bool, false).fallback("false"),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/gateway/migrate/backends/apply",
        "backend_migration_apply",
    )
    .router("backend_migration")
    .body("ApplyBody", false)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/gateway/migrate/backends/restore",
        "backend_migration_restore",
    )
    .router("backend_migration")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/gateway/migrate/backends/status",
        "backend_migration_status",
    )
    .router("backend_migration")
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::records::record! {
    pub struct Target {
        home: std::path::PathBuf,
        profile: Option<String>,
        requested: Option<String>,
    }
}

crate::native::records::record! {
    pub struct Launch {
        pid: i64,
        outcome: String,
        exit_code: Option<i64>,
        message: String => "",
    }
}

crate::native::failure::named! {
    UnknownProfile: ["Exception"],
}
