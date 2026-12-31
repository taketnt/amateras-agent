use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/gateway/migrate/backends/plan",
        "backend_migration_plan",
    )
    .params(&[
        Param::new("address", Kind::Str, false),
        Param::new("keep_webapp_address", Kind::Bool, false),
        Param::new("force_interrupt", Kind::Bool, false),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/gateway/migrate/backends/apply",
        "backend_migration_apply",
    )
    .body("ApplyBody", false)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/gateway/migrate/backends/restore",
        "backend_migration_restore",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/gateway/migrate/backends/status",
        "backend_migration_status",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
];
