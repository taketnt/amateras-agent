use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/config/raw", "get_config_raw").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/config/raw", "update_config_raw")
        .body("RawConfigUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/analytics/usage", "get_usage_analytics").params(&[
        Param::new("days", Kind::Int, false).range(1, 365),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/analytics/models", "get_models_analytics").params(&[
        Param::new("days", Kind::Int, false).range(1, 365),
        Param::new("profile", Kind::Str, false),
    ]),
];
