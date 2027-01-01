//! Offline selection against a host-supplied provider catalog and frozen session policy.
use super::{
    session_mutation_model::{prepare_model, refuse_persistent},
    session_policy::{pin_reasoning_effort, PolicyResult},
    session_state::SessionState,
};
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::{json, Value};

pub fn listing(catalog: &[Value], provider: Option<&str>, active: &str) -> Vec<Value> {
    catalog
        .iter()
        .filter_map(|item| {
            let p = item["provider"].as_str()?;
            let model = item["model"].as_str().filter(|s| !s.is_empty())?;
            if !ADOPTED_PROVIDERS.contains(&p) || provider.is_some_and(|v| v != p) {
                return None;
            }
            Some(json!({"model":model,"provider":p,"active":model==active}))
        })
        .collect()
}
pub fn prepare_switch(
    payload: &Value,
    prepared: &Value,
    profile: &Value,
    catalog: &[Value],
    generation: u64,
    current: u64,
) -> PolicyResult<Value> {
    if generation != current {
        return Err("stale_selection");
    }
    if payload.as_object().is_none_or(|m| {
        m.keys()
            .any(|k| !matches!(k.as_str(), "model" | "provider" | "confirm" | "reasoning"))
    }) {
        return Err("invalid_params");
    }
    prepare_model(payload, prepared, profile, |pick, _| {
        let name = pick["model"].as_str().ok_or("invalid_params")?;
        let mut matches = catalog.iter().filter(|item| {
            item["model"] == name
                && item["provider"]
                    .as_str()
                    .is_some_and(|p| ADOPTED_PROVIDERS.contains(&p))
                && (pick["provider"].is_null()
                    || pick["provider"] == ""
                    || item["provider"] == pick["provider"])
        });
        let item = matches.next().ok_or("unsupported_route")?;
        if matches.next().is_some() {
            return Err("ambiguous_provider");
        }
        let route = json!({"new_model":name,"target_provider":item["provider"],"base_url":item["base_url"],
            "api_mode":item["api_mode"],"context_length":item["context_length"]});
        Ok((
            route,
            item["warnings"].as_array().cloned().unwrap_or_default(),
            item["persistent"] == true,
        ))
    })
}
pub fn reasoning_selection(
    state: &mut SessionState,
    raw: &str,
    platform: &str,
    persist: bool,
    persistent_offered: bool,
) -> PolicyResult<Value> {
    let arg = raw.trim().to_ascii_lowercase();
    match arg.as_str() {
        "show" | "on" | "hide" | "off" => {
            Ok(json!({"platform":platform,"show_reasoning":matches!(arg.as_str(),"show"|"on")}))
        }
        "reset" if persist => Err("gateway.reasoning.reset_global_unsupported"),
        "reset" => {
            state.conversation.reasoning_override = None;
            Ok(json!({"evict":true}))
        }
        "" => Ok(json!({"current":state.conversation.reasoning_override})),
        effort => {
            refuse_persistent(effort, persistent_offered)?;
            let mut cfg = json!({});
            pin_reasoning_effort(&mut cfg, effort, true)?;
            state.conversation.reasoning_override = Some(json!(effort));
            Ok(json!({"config":cfg,"persist":persist,"evict":true}))
        }
    }
}
pub fn fast_selection(
    state: &mut SessionState,
    raw: &str,
    persist: bool,
    supported: impl FnOnce(&str) -> bool,
) -> PolicyResult<Value> {
    let (tier, saved) = match raw.trim().to_ascii_lowercase().as_str() {
        "fast" | "on" => (Some("priority"), "fast"),
        "normal" | "off" => (None, "normal"),
        "auto" => (Some("auto"), "auto"),
        "cold" => (Some("cold"), "cold"),
        "ultrafast" => (Some("ultrafast"), "ultrafast"),
        "" => return Ok(json!({"current":state.conversation.service_tier_override})),
        _ => return Err("gateway.fast.unknown_arg"),
    };
    if tier.is_some_and(|v| !supported(v)) {
        return Err("unsupported_tier");
    }
    state.conversation.service_tier_override = Some(json!(tier));
    Ok(json!({"service_tier":tier,"save_as":saved,"persist":persist,"evict":true}))
}
pub fn personality_selection(raw: &str, available: &Value) -> PolicyResult<Value> {
    let name = raw.trim();
    if name.is_empty() {
        return Ok(
            json!({"choices":available.as_object().ok_or("missing_personalities")?.keys().collect::<Vec<_>>()}),
        );
    }
    if matches!(name, "none" | "reset" | "off") {
        return Ok(json!({"personality":null,"evict":true}));
    }
    if !available[name].is_string() {
        return Err("unknown_personality");
    }
    Ok(json!({"personality":name,"evict":true}))
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        provider,
        context_length,
        model,
    }
    Cfg {
        providers,
        custom_providers,
        model_catalog_excluded_providers ["model_catalog", "excluded_providers"],
    }
    LocalModelCfg {
        provider,
        default,
        model,
        base_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        base_url,
        provider,
    }
    SessionRoute {
        api_mode,
        base_url,
        model,
        provider,
    }
}

crate::native::inputs::required! {
    ListingKwargs {
        current_model,
        current_provider,
    }
    ModelCfg {
        context_length,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    After {
        provider,
    }
    Cfg {
        custom_providers,
        model_catalog => {},
        providers,
    }
    Limit {
        suggestions || [],
    }
    ModelCfg {
        context_length,
        model,
    }
    Previous {
        model || "",
    }
    Rc {
        effort => "medium",
        enabled,
    }
}

crate::native::inputs::checks! {
    ModelCfg {
        context_length_is_not_null ["context_length"] ne => null,
    }
    Rc {
        enabled_is_false ["enabled"] eq => false,
    }
}
