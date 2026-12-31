use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] =
    &[
        Route::new("GET", "/api/delegation/routing", "get_delegation_routing")
            .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "PUT",
            "/api/delegation/backend",
            "select_delegation_backend",
        )
        .body("DelegationBackendSelect", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "PUT",
            "/api/delegation/backends/model_map",
            "save_model_routes",
        )
        .body("DelegationModelMapUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
        Route::new(
            "PUT",
            "/api/delegation/backends/profile_routes",
            "save_profile_routes",
        )
        .body("DelegationProfileRoutesUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    ];
