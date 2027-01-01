use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/model/info", "get_model_info")
        .router("models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/model/options", "get_model_options")
        .router("models")
        .params(&[
            Param::new("profile", Kind::Str, false),
            Param::new("refresh", Kind::Bool, false).fallback("false"),
            Param::new("include_unconfigured", Kind::Bool, false).fallback("false"),
            Param::new("explicit_only", Kind::Bool, false).fallback("false"),
            Param::new("picker_usage", Kind::Bool, false).fallback("false"),
        ]),
    Route::new(
        "GET",
        "/api/model/recommended-default",
        "get_recommended_default_model",
    )
    .router("models")
    .params(&[
        Param::new("provider", Kind::Str, false).fallback(""),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/model/auxiliary", "get_auxiliary_models")
        .router("models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/model/moa", "get_moa_models")
        .router("models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/model/moa", "set_moa_models")
        .router("models")
        .body("MoaConfigPayload", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/model/set", "set_model_assignment")
        .router("models")
        .body("ModelAssignment", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    ModelCfg {
        name => "",
        provider => "",
        base_url => "",
        context_length,
    }
    Cfg {
        auxiliary => {},
        model => {},
        moa,
    }
    SlotCfg {
        base_url => "",
        provider => "auto",
        model => "",
        reasoning_effort,
    }
    RawCfg {
        moa,
    }
}

pub const ORDERED_CAPABILITY_FIELDS: &[&str] = &[
    "supports_tools",
    "supports_vision",
    "supports_reasoning",
    "context_window",
    "max_output_tokens",
    "model_family",
];

pub const ORDERED_MOA_PRESET_FIELDS: &[&str] = &[
    "reference_temperature",
    "aggregator_temperature",
    "reference_timeout",
    "degraded_reference_policy",
    "fanout",
    "enabled",
];

crate::native::inputs::fields! {
    Payload {
        providers => [],
    }
}

pub const MODEL_INFO_PROBE_BUDGET_S: f64 = 5.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    SlotCfg {
        reasoning_effort || "",
    }
}

crate::native::inputs::required! {
    Entry {
        key,
    }
    ExistingMoa {
        privacy_filter,
    }
    Normalized {
        presets,
    }
    Updated {
        moa,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ExistingMoa {
        privacy_filter ["privacy_filter"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        auxiliary => {},
        moa,
        model => {},
    }
    Entry {
        inherit_from,
    }
    ExistingMoa {
        active_preset,
        default_preset,
        presets,
    }
    ModelCfg {
        base_url => "",
        context_length,
        name => "",
        provider => "",
    }
    Normalized {
        default_preset,
    }
    RawCfg {
        moa,
    }
    Row {
        models || [],
        slug => "",
    }
    SlotCfg {
        base_url => "",
        provider => "auto",
    }
}

crate::native::inputs::assign! {
    Normalized {
        set_active_preset ["active_preset"],
        set_default_preset ["default_preset"],
    }
    Raw {
        set_privacy_filter ["privacy_filter"],
    }
}

crate::native::inputs::normalized! {
    Row {
        slug_lower ["slug"] lower true false => "",
    }
}
