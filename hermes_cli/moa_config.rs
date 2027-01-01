use serde_json::Value;
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Privacy {
    #[default]
    Off,
    Display,
    Full,
}
pub fn coerce_privacy_filter(raw: &Value) -> Privacy {
    if raw == true {
        return Privacy::Full;
    }
    match raw
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "display" => Privacy::Display,
        "full" | "true" | "on" | "yes" | "1" => Privacy::Full,
        _ => Privacy::Off,
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        default_preset,
    }
}

pub const ORDERED_FLAT_PRESET_KEYS: &[&str] = &[
    "reference_models",
    "aggregator",
    "reference_temperature",
    "aggregator_temperature",
    "reference_timeout",
    "degraded_reference_policy",
    "fanout",
    "enabled",
];

pub fn matches_aggregator_slot_fields(value: &str) -> bool {
    matches!(value, "provider" | "model" | "reasoning_effort")
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        effort,
        enabled,
    }
    Raw {
        active_preset || "",
        aggregator,
        aggregator_temperature,
        default_preset || "",
        degraded_reference_policy || "loud",
        enabled,
        fanout,
        moa,
        presets,
        privacy_filter,
        reference_models,
        reference_temperature,
        reference_timeout,
    }
    Slot {
        enabled,
        model || "",
        provider || "",
        reasoning_effort,
    }
    Value {
        mode || "",
        n,
    }
}

crate::native::inputs::required! {
    Cfg {
        presets,
    }
    Slot {
        model,
        provider,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    RawMoa {
        presets ["presets"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        default_preset,
    }
    Merged {
        moa,
    }
    Preset {
        aggregator,
        enabled => true,
        reference_models,
    }
    RawMoa {
        presets,
    }
}

crate::native::inputs::assign! {
    Clean {
        set_enabled ["enabled"],
        set_reasoning_effort ["reasoning_effort"],
    }
    MergedMoa {
        set_presets ["presets"],
    }
}

crate::native::inputs::normalized! {
    Raw {
        active_preset_strip ["active_preset"] trim true true => "",
        degraded_reference_policy_strip_lower ["degraded_reference_policy"] trim_lower true true => "loud",
    }
    Slot {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    Value {
        mode_strip_lower ["mode"] trim_lower true true => "",
    }
}
