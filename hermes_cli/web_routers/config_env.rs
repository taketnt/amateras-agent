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

pub fn lookup_transport_labels(key: &str) -> Option<&'static str> {
    match key {
        "chat_completions" => Some("Chat Completions"),
        "codex_responses" => Some("Responses API"),
        "anthropic_messages" => Some("Anthropic Messages"),
        _ => None,
    }
}

pub const ORDERED_SNAKE_ORIGIN_BOUND_FIELDS: &[&str] = &[
    "api_key",
    "key_env",
    "api_key_env",
    "key_cmd",
    "extra_headers",
];

pub fn matches_desktop_api_modes(value: &str) -> bool {
    matches!(
        value,
        "chat_completions" | "codex_responses" | "anthropic_messages"
    )
}

pub fn lookup_transport_routes(key: &str) -> Option<&'static str> {
    match key {
        "chat_completions" => Some("/chat/completions"),
        "codex_responses" => Some("/responses"),
        "anthropic_messages" => Some("/messages"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Payload {
        data,
    }
}

pub const REVEAL_MAX_PER_WINDOW: usize = 5;
pub const REVEAL_WINDOW_SECONDS: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    CatMeta {
        advanced => false,
        category => "",
        description => "",
        provider => "",
        provider_label => "",
        provider_primary => false,
        provider_profiles => [],
        url,
    }
    Existing {
        advanced => true,
        auxiliary,
        delegation,
        description,
        model,
        name,
        provider,
        url,
    }
    Profile {
        provider,
    }
    Raw {
        providers,
    }
    RawEntry {
        api || "",
        base_url,
        default_model,
        discover_models => true,
        model,
        name,
        url,
    }
}

crate::native::inputs::required! {
    Cfg {
        model,
    }
    Entry {
        base_url,
        key_env,
        models,
        name,
    }
    Raw {
        providers,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        api_mode_or_transport ["api_mode", "transport"],
        base_url_or_api ["base_url", "api"],
        model_or_default_model ["model", "default_model"],
    }
    RawEntry {
        base_url_or_url_or_api ["base_url", "url", "api"],
        model_or_default_model ["model", "default_model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        reasoning_overrides,
    }
    Cfg {
        agent,
        custom_providers,
        providers,
    }
    Deleg {
        base_url,
        provider || "",
    }
    Entry {
        api || "",
        api_mode,
        base_url,
        default_model,
        discover_models => true,
        model,
        models,
        provider,
        provider_key,
        transport || "",
    }
    Merged {
        auxiliary,
        model,
    }
    ModelCfg {
        base_url => "",
        name => "",
    }
    Result {
        found,
    }
}

crate::native::inputs::edits! {
    Entry {
        pop_api_mode remove ["api_mode"] => null,
        pop_key_env remove ["key_env"] => null,
        pop_transport remove ["transport"] => null,
    }
    Level {
        pop_context_length remove ["context_length"] => null,
    }
    ModelCfg {
        pop_context_length remove ["context_length"] => null,
    }
}

crate::native::inputs::assign! {
    AgentCfg {
        set_reasoning_overrides ["reasoning_overrides"],
    }
    Cfg {
        set_agent ["agent"],
        set_model ["model"],
        set_providers ["providers"],
    }
    Entry {
        set_api_mode ["api_mode"],
        set_key_env ["key_env"],
        set_model ["model"],
        set_models ["models"],
        set_provider_primary ["provider_primary"],
    }
    Level {
        set_context_length ["context_length"],
    }
    ModelCfg {
        set_context_length ["context_length"],
        set_key_env ["key_env"],
    }
    Response {
        set_id ["id"],
        set_ok ["ok"] => true,
    }
    Row {
        set_category ["category"] => "custom",
    }
}

crate::native::inputs::checks! {
    Entry {
        has_key_env ["key_env"] truthy,
        has_provider_key ["provider_key"] truthy,
    }
    Result {
        has_found ["found"] truthy,
    }
}

crate::native::inputs::normalized! {
    Deleg {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Entry {
        api_strip ["api"] trim false true => "",
        key_env_strip ["key_env"] trim true true => "",
        name_lower ["name"] lower false false,
    }
    ModelCfg {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    RawEntry {
        api_strip ["api"] trim false true => "",
    }
}
