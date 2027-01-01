use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/delegation/routing", "get_delegation_routing")
        .router("delegation")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "PUT",
        "/api/delegation/backend",
        "select_delegation_backend",
    )
    .router("delegation")
    .body("DelegationBackendSelect", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "PUT",
        "/api/delegation/backends/model_map",
        "save_model_routes",
    )
    .router("delegation")
    .body("DelegationModelMapUpdate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "PUT",
        "/api/delegation/backends/profile_routes",
        "save_profile_routes",
    )
    .router("delegation")
    .body("DelegationProfileRoutesUpdate", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        options,
    }
}

crate::native::inputs::required! {
    Block {
        options,
        profiles,
    }
    Entry {
        fallback_providers,
    }
    Row {
        name,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        provider_or_base_url ["provider", "base_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Block {
        default_field ["default"],
    }
    Entry {
        fallback_providers,
    }
    ModelMap {
        options,
    }
    Routes {
        profiles,
    }
    Row {
        base_url,
        description,
        model,
        name,
        provider,
    }
}

crate::native::inputs::assign! {
    Block {
        set_default ["default"],
    }
    Row {
        set_fallback_providers ["fallback_providers"],
        set_reasoning_effort ["reasoning_effort"],
        set_service_tier ["service_tier"],
    }
}

crate::native::inputs::checks! {
    Row {
        has_description ["description"] truthy,
        has_model ["model"] truthy,
        has_name ["name"] truthy,
    }
}
