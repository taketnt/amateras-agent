use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("POST", "/api/gateway/restart", "restart_gateway").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/gateway/migrate/plan", "gateway_migrate_plan"),
    Route::new("POST", "/api/gateway/migrate", "gateway_migrate"),
    Route::new("POST", "/api/gateway/drain", "gateway_drain"),
];
pub const STATUS_ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/actions/{name}/status", "get_action_status").params(&[
            Param::new("name", Kind::Str, true),
            Param::new("lines", Kind::Int, false),
            Param::new("action_id", Kind::Str, false),
            Param::new("profile", Kind::Str, false),
        ]),
    ];
