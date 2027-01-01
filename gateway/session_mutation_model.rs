//! Offline model selection. Route checks are provided by the owning host.
use super::{session_policy::*, session_route_identity::ROUTE_BOUND_KEYS};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub fn is_model_reset(payload: &Value) -> PolicyResult<bool> {
    let model = payload["model"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("invalid_params")?;
    let reset = model.trim().eq_ignore_ascii_case("reset");
    if reset
        && payload
            .as_object()
            .unwrap()
            .keys()
            .any(|k| !matches!(k.as_str(), "model" | "confirm"))
    {
        return Err("invalid_params");
    }
    Ok(reset)
}
pub fn refuse_persistent(effort: &str, offered: bool) -> PolicyResult<()> {
    if effort.trim().eq_ignore_ascii_case("persistent") && !offered {
        return Err("invalid_params");
    }
    Ok(())
}
pub fn prepare_model(
    payload: &Value,
    prepared: &Value,
    profile: &Value,
    resolve: impl FnOnce(&Value, &Value) -> PolicyResult<(Value, Vec<Value>, bool)>,
) -> PolicyResult<Value> {
    let snapshot = &prepared["snapshot"];
    let mut old = restore_policy(&snapshot["receipt"]["policy"])?;
    let mut cfg = decode(&old, "config_json")?;
    let reset = is_model_reset(payload)?;
    let mut pick = payload.clone();
    if reset {
        let (model, provider) = profile_target(profile);
        if model.is_empty() || old["ignore_user_config"] == true {
            return Err("invalid_params");
        }
        if (old["model"] == model || (old["model"].is_null() && cfg["model"]["default"] == model))
            && (provider.is_empty() || cfg["model"]["provider"] == provider)
        {
            return Ok(json!({"status":"noop","model":model}));
        }
        pick = json!({"model":model,"provider":provider});
    }
    let (route, warnings, persistent) = resolve(&pick, &cfg)?;
    let model = route["new_model"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("model_resolution_failed")?;
    let provider = route["target_provider"]
        .as_str()
        .filter(|p| !p.trim().is_empty())
        .ok_or("model_resolution_failed")?;
    if provider.trim().eq_ignore_ascii_case("nous")
        || route["base_url"]
            .as_str()
            .is_some_and(|s| s.contains(['@', '?', '#']))
    {
        return Err("model_resolution_failed");
    }
    if let Some(v) = payload.get("reasoning") {
        let effort = v.as_str().ok_or("invalid_params")?;
        refuse_persistent(effort, persistent)?;
        pin_reasoning_effort(&mut cfg, effort, true)?;
    }
    if !reset && !warnings.is_empty() {
        let mut kinds: Vec<_> = warnings.iter().filter_map(|v| v["kind"].as_str()).collect();
        kinds.sort_unstable();
        let binding = json!({"target":[model,provider,route["base_url"],route["api_mode"]],
            "current":[old["model"],cfg["model"]["provider"],cfg["model"]["base_url"]],
            "session":[snapshot["target"],snapshot["target_revision"]],"guards":kinds});
        let token = format!("{:x}", Sha256::digest(binding.to_string().as_bytes()));
        if payload["confirm"].as_str() != Some(token.as_str()) {
            let message = warnings
                .iter()
                .filter_map(|w| w["message"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            return Ok(
                json!({"status":"confirmation_required","confirm_required":true,"confirm":token,
                "target_model":model,"target_provider":provider,"confirm_message":message,"warnings":warnings}),
            );
        }
    }
    let block = ensure_section(&mut cfg, "model")?;
    for key in ROUTE_BOUND_KEYS {
        block.as_object_mut().unwrap().remove(key);
    }
    block["default"] = json!(model);
    block["provider"] = json!(provider);
    for k in ["base_url", "api_mode", "context_length"] {
        if !route[k].is_null() {
            block[k] = route[k].clone();
        }
    }
    if follows_profile(&old) {
        block["selection_profile"] = json!(profile_target(profile));
    }
    old["model"] = json!(model);
    old["config_json"] = json!(cfg.to_string());
    let mut out = prepared.clone();
    out["policy"] = old;
    Ok(out)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        providers,
        custom_providers,
    }
}

crate::native::records::record! {
    pub struct Route {
        provider: String,
        model: String,
        base_url: String,
        api_key: serde_json::Value,
        api_mode: String => "",
    }
}

crate::native::inputs::fields! {
    Payload {
        confirm,
        provider => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        api_mode || "",
        base_url || "",
    }
    Entry {
        model,
        name || "",
    }
    Model {
        aliases,
    }
    Snapshot {
        target,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        custom_providers,
        providers,
    }
    Profile {
        model,
    }
    Raw {
        model,
    }
    Runtime {
        api_mode,
        base_url || "",
        provider || "",
    }
}

crate::native::inputs::required! {
    Frozen {
        model,
    }
    Kwargs {
        explicit_provider,
    }
    Payload {
        confirm,
        model,
        reasoning,
    }
    Prepared {
        snapshot,
    }
    Snapshot {
        receipt,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        reasoning ["reasoning"],
        status ["status"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        custom_providers,
        providers,
    }
    Entry {
        provider_key || "",
    }
    Resolution {
        providers,
    }
}

crate::native::inputs::assign! {
    Frozen {
        set_model ["model"],
    }
    Resolved {
        set_custom_providers ["custom_providers"],
        set_profile_custom_count ["_profile_custom_count"],
        set_providers ["providers"],
    }
}

crate::native::inputs::normalized! {
    Entry {
        key_env_strip ["key_env"] trim true true => "",
    }
}
