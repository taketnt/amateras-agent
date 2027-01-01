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

use crate::amateras_constants::parse_reasoning_effort;
use serde_json::json;
pub const DEFAULT_MOA_PRESET_NAME: &str = "default";
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
}
pub fn fanout(raw: &Value) -> String {
    let mode = raw
        .as_str()
        .unwrap_or_else(|| text(raw, "mode"))
        .trim()
        .to_ascii_lowercase();
    let count = match mode.as_str() {
        "per_iteration" => return mode,
        "every_n" => number(&raw["n"]),
        _ => mode
            .strip_prefix("every_n:")
            .and_then(|s| number(&json!(s))),
    };
    match count.unwrap_or_default() as u64 {
        0 => "user_turn".into(),
        1 => "per_iteration".into(),
        n => format!("every_n:{n}"),
    }
}
fn slot(raw: &Value, reference: bool) -> Option<Value> {
    let provider = text(raw, "provider");
    let model = text(raw, "model");
    if provider.is_empty() || model.is_empty() || provider.eq_ignore_ascii_case("moa") {
        return None;
    }
    let mut row = json!({"provider":provider,"model":model});
    if reference {
        row["enabled"] = super::tools_config::parse_enabled_flag(&raw["enabled"], true).into()
    }
    if let Some(parsed) = parse_reasoning_effort(&raw["reasoning_effort"]) {
        if parsed["enabled"] == false {
            row["reasoning_effort"] = "none".into()
        } else if let Some(s) = parsed["effort"].as_str() {
            row["reasoning_effort"] = s.into()
        }
    }
    Some(row)
}
fn references(value: &Value) -> Vec<Value> {
    let parsed = if let Some(s) = value.as_str() {
        serde_json::from_str(s).unwrap_or(Value::Null)
    } else {
        value.clone()
    };
    match parsed {
        Value::Array(a) => a,
        v @ Value::Object(_) => vec![v],
        _ => Vec::new(),
    }
}
pub fn validate_moa_payload(raw: &Value) -> Vec<String> {
    if !raw.is_object() {
        return vec!["MoA config must be an object".into()];
    }
    let mut errors = Vec::new();
    let mut check = |name: &str, p: &Value| {
        if name.trim().is_empty() || name.trim() != name {
            errors.push(format!("Invalid preset name '{name}'"))
        }
        if !p.is_object() {
            errors.push(format!("Invalid preset '{name}'"));
            return;
        }
        let refs = references(&p["reference_models"]);
        if refs.is_empty() || p["reference_models"].is_string() {
            errors.push(format!("Missing references in '{name}'"))
        }
        for (i, item) in refs.iter().enumerate() {
            if slot(item, true).is_none() {
                errors.push(format!("Invalid reference {} in '{name}'", i + 1))
            }
        }
        if slot(&p["aggregator"], false).is_none() {
            errors.push(format!("Invalid aggregator in '{name}'"))
        }
        if !p["reference_timeout"].is_null()
            && number(&p["reference_timeout"]).is_none_or(|n| n <= 0.0)
        {
            errors.push(format!("Invalid timeout in '{name}'"))
        }
    };
    if let Some(map) = raw["presets"].as_object().filter(|m| !m.is_empty()) {
        for (name, p) in map {
            check(name, p)
        }
    } else {
        check(DEFAULT_MOA_PRESET_NAME, raw)
    }
    errors
}
fn preset(raw: &Value) -> Value {
    let refs = references(&raw["reference_models"])
        .iter()
        .filter_map(|v| slot(v, true))
        .collect::<Vec<_>>();
    let refs = if refs.is_empty() {
        json!([{"provider":"openai-codex","model":"gpt-6.1-sol","enabled":true},{"provider":"openrouter","model":"deepseek/deepseek-v4-pro","enabled":true}])
    } else {
        Value::Array(refs)
    };
    let agg = slot(&raw["aggregator"], false)
        .unwrap_or_else(|| json!({"provider":"openrouter","model":"anthropic/claude-opus-4.8"}));
    let policy = if text(raw, "degraded_reference_policy").eq_ignore_ascii_case("silent") {
        "silent"
    } else {
        "loud"
    };
    json!({"reference_models":refs,"aggregator":agg,"enabled":super::tools_config::parse_enabled_flag(&raw["enabled"],true),
 "reference_temperature":number(&raw["reference_temperature"]),"aggregator_temperature":number(&raw["aggregator_temperature"]),
 "reference_timeout":number(&raw["reference_timeout"]).filter(|n|*n>0.0),"degraded_reference_policy":policy,"fanout":fanout(&raw["fanout"])})
}
pub fn is_preset_field_path(parts: &[&str]) -> bool {
    matches!(parts.len(), 4 | 5)
        && parts[0] == "moa"
        && parts[1] == "presets"
        && !parts[2].is_empty()
        && parts[2].trim() == parts[2]
        && ORDERED_FLAT_PRESET_KEYS.contains(&parts[3])
        && (parts.len() == 4
            || parts[3] == "aggregator" && matches_aggregator_slot_fields(parts[4]))
}
pub fn normalize_moa_config(raw: &Value) -> Value {
    let mut presets = serde_json::Map::new();
    if let Some(rows) = raw["presets"].as_object() {
        for (name, p) in rows {
            if !name.trim().is_empty() {
                presets.insert(name.trim().into(), preset(p));
            }
        }
    }
    if presets.is_empty() {
        presets.insert(DEFAULT_MOA_PRESET_NAME.into(), preset(raw));
    }
    let mut default = text(raw, "default_preset");
    if !presets.contains_key(default) {
        default = presets.keys().next().unwrap()
    }
    let mut active = text(raw, "active_preset");
    if !presets.contains_key(active) {
        active = ""
    }
    let mut result = presets[default].clone();
    result["default_preset"] = default.into();
    result["active_preset"] = active.into();
    result["privacy_filter"] = match coerce_privacy_filter(&raw["privacy_filter"]) {
        Privacy::Off => "off",
        Privacy::Full => "full",
        Privacy::Display => "display",
    }
    .into();
    result["presets"] = Value::Object(presets);
    result
}
pub fn resolve_moa_preset(raw: &Value, name: Option<&str>) -> Option<Value> {
    let cfg = normalize_moa_config(raw);
    let key = name
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| text(&cfg, "default_preset"))
        .trim();
    cfg["presets"].get(key).cloned()
}
