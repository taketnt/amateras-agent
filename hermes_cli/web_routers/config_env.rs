use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const CONFIG_ROUTER: &[Route] = &[
    Route::new("GET", "/api/config", "get_config").params(&[
        Param::new("profile", Kind::Str, false),
        Param::new("include_defaults", Kind::Bool, false),
    ]),
    Route::new("GET", "/api/config/issues", "get_config_issues").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/config/defaults", "get_defaults"),
    Route::new("GET", "/api/config/schema", "get_schema").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("GET", "/api/egress/status", "get_egress_status").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
];
pub const ROUTER: &[Route] = &[
    Route::new("PUT", "/api/config", "update_config")
        .body("ConfigUpdate", true)
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("preserve_language", Kind::Bool, false),
        ]),
    Route::new("GET", "/api/env", "get_env_vars").params(&[Param::new(
        "profile",
        Kind::Str,
        false,
    )]),
    Route::new("PUT", "/api/env", "set_env_var")
        .body("EnvVarUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/providers/custom-endpoints",
        "list_custom_endpoints",
    )
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints",
        "upsert_custom_endpoint",
    )
    .body("CustomEndpointUpdate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints/{endpoint_id}/activate",
        "activate_custom_endpoint",
    )
    .params(&[
        Param::new("endpoint_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/providers/custom-endpoints/{endpoint_id}",
        "delete_custom_endpoint",
    )
    .params(&[
        Param::new("endpoint_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints/validate",
        "validate_custom_endpoint",
    )
    .body("CustomEndpointUpdate", true),
    Route::new(
        "POST",
        "/api/providers/validate",
        "validate_provider_credential",
    )
    .body("EnvVarUpdate", true),
    Route::new("DELETE", "/api/env", "remove_env_var")
        .body("EnvVarDelete", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/env/reveal", "reveal_env_var")
        .body("EnvVarReveal", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];
