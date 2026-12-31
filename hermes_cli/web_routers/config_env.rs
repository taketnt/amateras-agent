use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const CONFIG_ROUTER: &[Route] = &[
    Route::new("GET", "/api/config", "get_config")
        .router("config_env")
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("include_defaults", Kind::Bool, false).fallback("true"),
        ]),
    Route::new("GET", "/api/config/issues", "get_config_issues")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/config/defaults", "get_defaults").router("config_env"),
    Route::new("GET", "/api/config/schema", "get_schema")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/egress/status", "get_egress_status")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
];
pub const ROUTER: &[Route] = &[
    Route::new("PUT", "/api/config", "update_config")
        .router("config_env")
        .body("ConfigUpdate", true)
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("preserve_language", Kind::Bool, false).fallback("false"),
        ]),
    Route::new("GET", "/api/env", "get_env_vars")
        .router("config_env")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/env", "set_env_var")
        .router("config_env")
        .body("EnvVarUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/providers/custom-endpoints",
        "list_custom_endpoints",
    )
    .router("config_env")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints",
        "upsert_custom_endpoint",
    )
    .router("config_env")
    .body("CustomEndpointUpdate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints/{endpoint_id}/activate",
        "activate_custom_endpoint",
    )
    .router("config_env")
    .params(&[
        Param::new("endpoint_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/providers/custom-endpoints/{endpoint_id}",
        "delete_custom_endpoint",
    )
    .router("config_env")
    .params(&[
        Param::new("endpoint_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/providers/custom-endpoints/validate",
        "validate_custom_endpoint",
    )
    .router("config_env")
    .body("CustomEndpointUpdate", true),
    Route::new(
        "POST",
        "/api/providers/validate",
        "validate_provider_credential",
    )
    .router("config_env")
    .body("EnvVarUpdate", true),
    Route::new("DELETE", "/api/env", "remove_env_var")
        .router("config_env")
        .body("EnvVarDelete", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/env/reveal", "reveal_env_var")
        .router("config_env")
        .body("EnvVarReveal", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    ModelCfg {
        name => "",
        base_url => "",
    }
    Cfg {
        providers,
        custom_providers,
        agent,
    }
    AgentCfg {
        reasoning_overrides,
    }
}
