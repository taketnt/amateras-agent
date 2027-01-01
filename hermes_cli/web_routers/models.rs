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

use super::_common::{edit_settings, settings_owner, ProfileSettings};
use crate::{
    agent::process_transport::{is_local_server, Transport},
    hermes_cli::{
        config_worker_save::merge_partial_save,
        inventory::build_model_options_payload,
        moa_config::{normalize_moa_config, validate_moa_payload},
        model_catalog::get_default_model_from_cache,
        web_deps::{Host, Invocation},
        web_server_sessions::Response as Reply,
    },
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const AUXILIARY_TASKS: &[&str] = &[
    "vision",
    "compression",
    "approval",
    "mcp",
    "title_generation",
    "review",
    "voice_chat",
    "triage_specifier",
    "kanban_decomposer",
    "profile_describer",
    "curator",
];
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}
fn main_fields(cfg: &Value) -> (&str, &str) {
    let m = &cfg["model"];
    let name = m
        .as_str()
        .or_else(|| m["default"].as_str())
        .or_else(|| m["name"].as_str())
        .unwrap_or_default();
    (name, text(m, "provider"))
}
pub fn info(cfg: &Value, detected: u64, capabilities: &Value) -> Value {
    let (name, provider) = main_fields(cfg);
    let mut caps = json!({});
    let (auto, pin) = if name.is_empty() {
        (0, 0)
    } else {
        for key in ORDERED_CAPABILITY_FIELDS {
            if let Some(v) = capabilities.get(*key) {
                if !v.is_array() && !v.is_object() {
                    caps[*key] = v.clone()
                }
            }
        }
        (
            detected,
            cfg["model"]["context_length"].as_u64().unwrap_or_default(),
        )
    };
    json!({"model":name,"provider":provider,"auto_context_length":auto,"config_context_length":pin,"effective_context_length":if pin>0{pin}else{auto},"capabilities":caps})
}
fn safe_base(slot: &Value) -> &str {
    let url = text(slot, "base_url");
    if url.contains(['@', '?', '#']) {
        ""
    } else {
        url
    }
}
fn aux_row(name: &str, slot: &Value, local: &impl Fn(&str, &str) -> Transport) -> Value {
    let provider = slot["provider"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("auto");
    let url = safe_base(slot);
    json!({"task":name,"provider":provider,"model":text(slot,"model"),"base_url":url,
 "reasoning_effort":slot["reasoning_effort"].as_str().filter(|s|!s.is_empty()),"local_endpoint":is_local_server(local(url,provider))})
}
pub fn auxiliary(cfg: &Value, plugins: &[Value], local: impl Fn(&str, &str) -> Transport) -> Value {
    let aux = &cfg["auxiliary"];
    let mut tasks = AUXILIARY_TASKS
        .iter()
        .map(|key| aux_row(key, &aux[*key], &local))
        .collect::<Vec<_>>();
    let mut seen = AUXILIARY_TASKS.iter().copied().collect::<BTreeSet<_>>();
    for plugin in plugins {
        let key = text(plugin, "key");
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        let slot = &aux[key];
        let mut row = aux_row(key, slot, &local);
        row["label"] = plugin["display_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(key)
            .into();
        row["hint"] = text(plugin, "description").into();
        row["plugin"] = text(plugin, "plugin").into();
        let base = plugin["inherit_from"].as_str().filter(|s| !s.is_empty());
        row["inherit_from"] = json!(base);
        if let Some(base) = base {
            let pinned = !matches!(text(slot, "provider"), "" | "auto")
                || !text(slot, "model").is_empty()
                || !safe_base(slot).is_empty();
            let effective = if pinned { slot } else { &aux[base] };
            row["effective"] = json!({"provider":text(effective,"provider"),"model":text(effective,"model"),"base_url":safe_base(effective)})
        }
        tasks.push(row)
    }
    let (model, provider) = main_fields(cfg);
    json!({"tasks":tasks,"main":{"provider":provider,"model":model}})
}
pub fn save_moa(cfg: &mut Value, body: &Value) -> Reply {
    if !validate_moa_payload(body).is_empty() {
        return Err(422);
    }
    let existing = &cfg["moa"];
    let flat = body["presets"].as_object().is_none_or(|o| o.is_empty());
    let mut raw = body.clone();
    raw["privacy_filter"] = existing["privacy_filter"].clone();
    if flat {
        raw["active_preset"] = Value::Null;
        raw["default_preset"] = Value::Null
    }
    let mut normalized = normalize_moa_config(&raw);
    if flat {
        let presets = &existing["presets"];
        let name = text(existing, "default_preset");
        if presets.get(name).is_some() && !name.is_empty() {
            let default = normalized["presets"]["default"].clone();
            normalized["presets"] = json!({(name):default});
            normalized["default_preset"] = name.into();
        }
        let active = text(existing, "active_preset");
        if presets.get(active).is_some() {
            normalized["active_preset"] = active.into()
        }
    }
    let mut merged = merge_partial_save(existing, &normalized);
    if !flat {
        if let Some(m) = merged["presets"].as_object_mut() {
            m.retain(|k, _| normalized["presets"].get(k).is_some())
        }
    }
    cfg["moa"] = merged;
    normalized["ok"] = true.into();
    Ok(normalized)
}

pub trait ModelCatalog {
    fn manifest(&self, refresh: bool) -> Reply;
    fn capabilities(&self, _provider: &str, _model: &str) -> Value {
        Value::Null
    }
    fn detected_context(&self, _provider: &str, _model: &str, _url: &str) -> u64 {
        0
    }
    fn plugins(&self) -> Vec<Value> {
        vec![]
    }
    fn transport(&self, url: &str, provider: &str) -> Transport {
        Transport::classify(
            url,
            provider,
            |_| false,
            |s| {
                let host = crate::utils::urls::base_url_origin(s).1;
                host == "localhost"
                    || host
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
            },
        )
    }
    fn compatible(&self) -> bool {
        true
    }
    fn picker_usage(&self, _options: &mut Value) {}
}
pub struct ModelProfile<'a> {
    pub settings: &'a dyn ProfileSettings,
    pub catalog: &'a dyn ModelCatalog,
}
pub struct Models<'a> {
    pub profiles: BTreeMap<String, ModelProfile<'a>>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl ModelProfile<'_> {
    fn read(&self, op: &str, args: &Value) -> Reply {
        let cfg = self.settings.load()?;
        if !cfg.is_object() {
            return Err(503);
        }
        match op {
            "get_model_info" => {
                let (name, provider) = main_fields(&cfg);
                if name.is_empty() {
                    return Ok(info(&cfg, 0, &Value::Null));
                }
                let context =
                    self.catalog
                        .detected_context(provider, name, safe_base(&cfg["model"]));
                Ok(info(
                    &cfg,
                    context,
                    &self.catalog.capabilities(provider, name),
                ))
            }
            "get_moa_models" => Ok(normalize_moa_config(&cfg["moa"])),
            "get_auxiliary_models" => {
                Ok(auxiliary(&cfg, &self.catalog.plugins(), |url, provider| {
                    self.catalog.transport(url, provider)
                }))
            }
            "get_model_options" => {
                if !self.catalog.compatible() {
                    return Err(503);
                }
                let manifest = self.catalog.manifest(args["refresh"] == true)?;
                let mut options = build_model_options_payload(
                    &cfg,
                    &manifest,
                    args["include_unconfigured"] == true,
                );
                if args["explicit_only"] == true {
                    if let Some(rows) = options["providers"].as_array_mut() {
                        rows.retain(|r| r["has_explicit_models"] == true)
                    }
                }
                if args["picker_usage"] == true {
                    self.catalog.picker_usage(&mut options)
                }
                Ok(options)
            }
            "get_recommended_default_model" => {
                let provider = text(args, "provider").to_ascii_lowercase();
                let manifest = self.catalog.manifest(false).unwrap_or_default();
                let preferred = get_default_model_from_cache(&manifest, &provider);
                let models = if crate::providers::ADOPTED_PROVIDERS.contains(&provider.as_str()) {
                    crate::hermes_cli::models::provider_model_ids(&provider, &manifest)
                } else {
                    vec![]
                };
                let model =
                    crate::hermes_cli::models::pick_silent_default_model(&models, preferred);
                Ok(json!({"provider":provider,"model":model,"free_tier":null}))
            }
            _ => Err(403),
        }
    }
}
impl Host for Models<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                (
                    "GET",
                    "get_model_info"
                    | "get_moa_models"
                    | "get_auxiliary_models"
                    | "get_recommended_default_model"
                    | "get_model_options",
                ) => true,
                ("POST", "set_model_assignment") | ("PUT", "set_moa_models") => self.writable,
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let p = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let op = call.request.route.operation;
        if op == "set_model_assignment" {
            return crate::hermes_cli::web_server_config::assign_model(p, call.json.ok_or(422u16)?);
        }
        if op == "set_moa_models" {
            return edit_settings(p.settings, |cfg| save_moa(cfg, call.json.ok_or(422u16)?));
        }
        p.read(op, &args)
    }
}
