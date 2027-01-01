//! Pure bootstrap projection. Host resolves profile policy locally without credentials.
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc};
pub const KEYS: [&str; 3] = [
    "fallback_model",
    "ephemeral_system_prompt",
    "prefill_messages",
];
const INVALID: &str = "invalid_managed_worker_bootstrap";
fn clean(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(clean),
        Value::Object(o) => o.iter().all(|(k, v)| {
            let key = k.to_ascii_lowercase().replace('-', "_");
            !matches!(
                key.as_str(),
                "api_key"
                    | "key"
                    | "token"
                    | "access_token"
                    | "refresh_token"
                    | "password"
                    | "secret"
                    | "authorization"
                    | "headers"
                    | "credentials"
                    | "cookie"
                    | "env"
            ) && clean(v)
        }),
        _ => true,
    }
}
fn dict_list(v: &Value) -> bool {
    v.is_null() || v.as_array().is_some_and(|a| a.iter().all(Value::is_object))
}
fn validate(v: &Value) -> Result<(), &'static str> {
    if !v
        .as_object()
        .is_some_and(|m| m.len() == KEYS.len() && KEYS.iter().all(|k| m.contains_key(*k)))
        || !dict_list(&v["fallback_model"])
        || !dict_list(&v["prefill_messages"])
        || !(v["ephemeral_system_prompt"].is_null() || v["ephemeral_system_prompt"].is_string())
        || !clean(v)
    {
        return Err(INVALID);
    }
    if let Some(rows) = v["fallback_model"].as_array() {
        for r in rows {
            if !r.as_object().is_some_and(|o| {
                o.keys()
                    .all(|k| matches!(k.as_str(), "model" | "provider" | "api_mode"))
                    && o.values().all(Value::is_string)
            }) {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}
pub fn construct_kwargs(frame: &Value) -> Result<Value, &'static str> {
    let policy = frame["policy"].as_object().ok_or(INVALID)?;
    let raw = match policy.get("request_json") {
        None | Some(Value::Null) => "{}",
        Some(v) => v.as_str().ok_or(INVALID)?,
    };
    let req: Value =
        serde_json::from_str(if raw.is_empty() { "{}" } else { raw }).map_err(|_| INVALID)?;
    if !req.is_object() {
        return Err(INVALID);
    }
    if req["construct_v1"].is_null() {
        return Ok(json!({}));
    }
    validate(&req["construct_v1"])?;
    Ok(req["construct_v1"].clone())
}
#[derive(Default)]
pub struct Prefills {
    held: BTreeMap<String, Arc<Value>>,
}
pub struct StagedReceipt {
    pub receipt: Value,
    sid: String,
    publication: Option<Arc<Value>>,
}
impl Prefills {
    pub fn session_prefill(
        &mut self,
        sid: &str,
        ignore: bool,
        read: impl FnOnce() -> Value,
    ) -> Result<Value, &'static str> {
        if ignore {
            return Ok(Value::Null);
        }
        if let Some(v) = self.held.get(sid) {
            return Ok((**v).clone());
        }
        let v = read();
        if !dict_list(&v) || !clean(&v) {
            return Err(INVALID);
        }
        self.held.insert(sid.into(), Arc::new(v.clone()));
        Ok(v)
    }
    pub fn stage_session_prefill(
        &self,
        receipt: Value,
        ignore: bool,
        read: impl FnOnce() -> Value,
    ) -> Result<StagedReceipt, &'static str> {
        let sid = receipt["session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(INVALID)?
            .to_owned();
        let publication = if ignore {
            None
        } else {
            let v = read();
            if !dict_list(&v) || !clean(&v) {
                return Err(INVALID);
            }
            Some(Arc::new(v))
        };
        Ok(StagedReceipt {
            receipt,
            sid,
            publication,
        })
    }
    pub fn hold(&mut self, r: &StagedReceipt) {
        if let Some(v) = &r.publication {
            self.held.entry(r.sid.clone()).or_insert_with(|| v.clone());
        }
    }
    pub fn publish(&mut self, r: &StagedReceipt) {
        if let Some(v) = &r.publication {
            self.held.insert(r.sid.clone(), v.clone());
        }
    }
    pub fn withdraw(&mut self, r: &StagedReceipt) {
        if let Some(v) = &r.publication {
            if self.held.get(&r.sid).is_some_and(|old| Arc::ptr_eq(old, v)) {
                self.held.remove(&r.sid);
            }
        }
    }
    pub fn release_session_prefill(&mut self, sids: &[String]) {
        for sid in sids {
            self.held.remove(sid);
        }
    }
}
pub fn construct_inputs(
    safe_mode: bool,
    ignore: bool,
    fallback: &Value,
    channel: &str,
    skills: &str,
    prefill: &Value,
) -> Result<Value, &'static str> {
    let prompt = [if ignore { "" } else { channel }, skills]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let inputs = json!({"fallback_model":if safe_mode{None}else{Some(fallback)},"ephemeral_system_prompt":(!prompt.is_empty()).then_some(prompt),
        "prefill_messages":if ignore{None}else{Some(prefill)}});
    validate(&inputs)?;
    Ok(inputs)
}
/// Only explicitly authorized, pre-resolved routes. Never resolve a fallback here.
pub fn worker_route(
    frozen: &Value,
    runtime: &Value,
    allowed: impl FnOnce(&str, &str) -> bool,
) -> Result<Value, &'static str> {
    let provider = runtime["provider"].as_str().ok_or(INVALID)?;
    let base = runtime["base_url"].as_str().unwrap_or("");
    if !allowed(provider, base)
        || base.contains(['?', '#'])
        || (!base.is_empty() && crate::utils::url_safety::http_url_syntax_error(base).is_some())
    {
        return Err("route_refused");
    }
    let mut mode = runtime["api_mode"].clone();
    if !mode.is_null() && !mode.is_string() {
        return Err(INVALID);
    }
    if mode == "chat_completions" && provider != "custom" && frozen["model"]["api_mode"].is_null() {
        mode = Value::Null;
    }
    Ok(json!({"base_url":(!base.is_empty()).then_some(base),"api_mode":mode}))
}
pub fn checkpoint_agent_kwargs(config: &Value, defaults: &Value) -> Value {
    let c = &config["checkpoints"];
    let mut out = json!({});
    for (k, target) in [
        ("enabled", "checkpoints_enabled"),
        ("max_snapshots", "checkpoint_max_snapshots"),
        ("max_total_size_mb", "checkpoint_max_total_size_mb"),
        ("max_file_size_mb", "checkpoint_max_file_size_mb"),
    ] {
        out[target] = if k == "enabled" && c.is_boolean() {
            c.clone()
        } else {
            c.get(k).unwrap_or(&defaults[k]).clone()
        };
    }
    out
}
pub fn routing_agent_kwargs(config: &Value) -> Result<Value, &'static str> {
    let view = config_inputs::Config(config);
    let r = view.provider_routing();
    let score = view
        .openrouter_min_coding_score()
        .as_f64()
        .filter(|n| (0.0..=1.0).contains(n));
    let out = json!({"providers_allowed":r["only"],"providers_ignored":r["ignore"],"providers_order":r["order"],
        "provider_sort":r["sort"],"provider_require_parameters":r["require_parameters"].as_bool().unwrap_or(false),
        "provider_data_collection":r["data_collection"],"openrouter_min_coding_score":score,"service_tier":config["agent"]["service_tier"]});
    if clean(&out) {
        Ok(out)
    } else {
        Err(INVALID)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        checkpoints => {},
        provider_routing,
        openrouter_min_coding_score ["openrouter", "min_coding_score"],
        agent_service_tier ["agent", "service_tier"] => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        agent || {},
        openrouter || {},
        provider_routing || {},
    }
    Runtime {
        api_mode,
        base_url,
        provider,
    }
}

crate::native::inputs::required! {
    Construct {
        fallback_model,
    }
    Frame {
        policy,
    }
    Inputs {
        ephemeral_system_prompt,
        fallback_model,
        prefill_messages,
    }
    Receipt {
        session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Construct {
        fallback_model ["fallback_model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        checkpoints => {},
    }
    Frozen {
        model || {},
    }
    Pr {
        ignore,
        only,
        order,
    }
}

crate::native::inputs::checks! {
    Runtime {
        provider_is_not_custom ["provider"] ne => "custom",
    }
}
