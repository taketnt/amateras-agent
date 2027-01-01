use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/config/raw", "get_config_raw")
        .router("analytics")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/config/raw", "update_config_raw")
        .router("analytics")
        .body("RawConfigUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/analytics/usage", "get_usage_analytics")
        .router("analytics")
        .params(&[
            Param::new("days", Kind::Int, false)
                .fallback("30")
                .range(1, 365),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/analytics/models", "get_models_analytics")
        .router("analytics")
        .params(&[
            Param::new("days", Kind::Int, false)
                .fallback("30")
                .range(1, 365),
            Param::new("profile", Kind::Str, false),
        ]),
];

crate::native::inputs::fields! {
    @module runtime_inputs;
    Target {
        last_used_at || 0,
        sessions || 0,
    }
}

crate::native::inputs::required! {
    Aux {
        last_used_at,
    }
    Row {
        model,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Aux {
        last_used_at,
        model || "unknown",
    }
    Row {
        last_used_at || 0,
        model || "",
        sessions || 0,
    }
    Target {
        input_tokens || 0,
        output_tokens || 0,
    }
}

crate::native::inputs::assign! {
    Row {
        set_tool_calls ["tool_calls"] => 0,
    }
    Target {
        set_avg_tokens_per_session ["avg_tokens_per_session"],
        set_last_used_at ["last_used_at"],
        set_sessions ["sessions"],
    }
    Totals {
        set_distinct_models ["distinct_models"],
    }
}

crate::native::inputs::checks! {
    Aux {
        last_used_at_is_not_null ["last_used_at"] ne => null,
    }
}
