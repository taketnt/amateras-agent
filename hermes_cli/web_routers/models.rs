use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/model/info", "get_model_info").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/model/options", "get_model_options").params(&[
        Param::new("profile", Kind::Str, false),
        Param::new("refresh", Kind::Bool, false),
        Param::new("include_unconfigured", Kind::Bool, false),
        Param::new("explicit_only", Kind::Bool, false),
        Param::new("picker_usage", Kind::Bool, false),
    ]),
    Route::new(
        "GET",
        "/api/model/recommended-default",
        "get_recommended_default_model",
    )
    .params(&[
        Param::new("provider", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/model/auxiliary", "get_auxiliary_models").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/model/moa", "get_moa_models").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/model/moa", "set_moa_models")
        .body("MoaConfigPayload", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/model/set", "set_model_assignment")
        .body("ModelAssignment", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];
