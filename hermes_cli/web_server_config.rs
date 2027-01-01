use serde_json::{json, Map, Value};
pub fn infer_type(v: &Value) -> &'static str {
    match v {
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::Array(_) => "list",
        Value::Object(_) => "object",
        _ => "string",
    }
}
/// Use only built-in defaults, never the user's live configuration.
pub fn build_schema_from_config(defaults: &Value) -> Value {
    fn visit(v: &Value, prefix: &str, fields: &mut Map<String, Value>) {
        if let Some(map) = v.as_object() {
            for (k, v) in map {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if path == "_config_version" {
                    continue;
                }
                if v.is_object() {
                    visit(v, &path, fields)
                } else {
                    let category = match prefix.split('.').next().unwrap_or("") {
                        "" => "general",
                        "privacy" => "security",
                        "context" => "agent",
                        "skills" => "agent",
                        "cron" => "agent",
                        "network" => "agent",
                        "models_dev" => "agent",
                        "checkpoints" => "agent",
                        "approvals" => "security",
                        "human_delay" => "display",
                        "dashboard" => "display",
                        "code_execution" => "agent",
                        "prompt_caching" => "agent",
                        "bot_mode" => "agent",
                        "goals" => "agent",
                        "updates" => "general",
                        "onboarding" => "agent",
                        "telegram" => "discord",
                        "mcp" => "agent",
                        "computer_use" => "agent",
                        "plugins" => "agent",
                        "doctor" => "general",
                        "runtime" => "agent",
                        "session" => "general",
                        "connections" => "agent",
                        "auth" => "security",
                        "fallback" => "agent",
                        key => key,
                    };
                    let description = path.replace('.', " → ").replace('_', " ");
                    let mut field =
                        json!({"type":infer_type(v),"description":description,"category":category});
                    if path == "terminal.backend" {
                        field["type"] = json!("select");
                        field["options"] = json!(crate::agent::terminal_env_provider::BUILTINS)
                    }
                    fields.insert(path, field);
                }
            }
        }
    }
    let mut fields = Map::new();
    visit(defaults, "", &mut fields);
    Value::Object(fields)
}
pub fn default_schema() -> Value {
    let mut fields = build_schema_from_config(&super::config_defaults::default_config());
    fields["model_context_length"] = json!({"type":"number","category":"general","description":"Context window size. Set to zero for automatic detection."});
    json!({"fields":fields,"category_order":["general","agent","terminal","display","delegation","memory","compression","security","browser","voice","tts","stt","logging","discord","auxiliary"]})
}

crate::hermes_cli::config::readers! {
    Cfg {
        memory,
        providers,
    }
    Config {
        model,
    }
    SlotCfg {
        base_url,
        model => "",
    }
    DiskCfg {
        model,
    }
}

pub fn matches_aux_task_slots(value: &str) -> bool {
    matches!(
        value,
        "vision"
            | "compression"
            | "approval"
            | "mcp"
            | "title_generation"
            | "review"
            | "voice_chat"
            | "triage_specifier"
            | "kanban_decomposer"
            | "profile_describer"
            | "curator"
    )
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    DiskModel {
        default_field ["default"] || "",
        provider || "",
    }
    Parsed {
        enabled,
    }
    Section {
        providers,
    }
    Value {
        command,
        type_field ["type"] || "",
    }
}

crate::native::inputs::required! {
    Entry {
        category,
        key,
    }
    Parsed {
        effort,
    }
    Row {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        model_context_length ["model_context_length"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        base_url_or_url_or_api ["base_url", "url", "api"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Block {
        reasoning_effort || "",
    }
    Cfg {
        memory,
        providers,
    }
    Config {
        model,
    }
    DiskCfg {
        model,
    }
    Entry {
        api,
        base_url,
        key,
        options,
        url,
    }
    Memory {
        provider,
    }
    ModelCfg {
        base_url,
    }
    ModelVal {
        context_length => 0,
        name => "",
    }
    RawEntry {
        key_env || "",
    }
}

crate::native::inputs::edits! {
    Config {
        pop_model_context_length remove ["model_context_length"] => 0,
        pop_model_meta remove ["_model_meta"] => null,
    }
    DiskModel {
        pop_context_length remove ["context_length"] => null,
    }
    SlotCfg {
        pop_base_url remove ["base_url"] => null,
        pop_reasoning_effort remove ["reasoning_effort"] => null,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_auxiliary ["auxiliary"],
        set_model ["model"],
    }
    Config {
        set_model ["model"],
        set_model_context_length ["model_context_length"],
    }
    DiskModel {
        set_context_length ["context_length"],
        set_default ["default"],
    }
    Entry {
        set_category ["category"],
    }
    ModelCfg {
        set_key_env ["key_env"],
    }
    Ordered {
        set_model_context_length ["model_context_length"],
    }
    Result {
        set_reasoning_effort ["reasoning_effort"],
    }
    SlotCfg {
        set_base_url ["base_url"],
        set_model ["model"],
        set_provider ["provider"],
        set_reasoning_effort ["reasoning_effort"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_key ["key"] truthy,
    }
}

crate::native::inputs::normalized! {
    DiskModel {
        default_field_strip ["default"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    ProviderEntry {
        base_url_strip ["base_url"] trim true true => "",
    }
    RawEntry {
        key_env_strip ["key_env"] trim true true => "",
    }
    SlotCfg {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Value {
        type_field_strip_lower ["type"] trim_lower true true => "",
    }
}
use super::{
    config_credential_values::normalize_env_value_for_write,
    config_providers::find_provider_entry,
    config_secret_refs::{
        aux_api_key_env, endpoint_api_key_env, is_env_reference, other_endpoint_reads,
    },
    model_assignment::{entry_points_elsewhere, validated_main_model_selection},
    model_selection_guards::{combined_selection_warning, selection_warnings},
    models::provider_model_ids,
    runtime_provider_backends::validate_endpoint,
    web_routers::{
        _common::{is_preview, section},
        config_env::endpoint_models,
        models::{ModelProfile, AUXILIARY_TASKS},
    },
};
use crate::{amateras_constants::parse_reasoning_effort, providers::ADOPTED_PROVIDERS};
use std::collections::BTreeMap;

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}

pub fn assignment_tasks(plugins: &[Value]) -> Vec<&str> {
    let mut tasks = AUXILIARY_TASKS.to_vec();
    for plugin in plugins {
        let key = field(plugin, "key");
        if !key.is_empty() && key != "__reset__" && !tasks.contains(&key) {
            tasks.push(key)
        }
    }
    tasks
}

pub fn stale_aux_pins(cfg: &Value, provider: &str, tasks: &[&str]) -> Vec<Value> {
    tasks
        .iter()
        .filter_map(|task| {
            let slot = &cfg["auxiliary"][*task];
            let pinned = field(slot, "provider");
            if ["", "main", "auto", provider]
                .iter()
                .any(|p| pinned.eq_ignore_ascii_case(p))
            {
                return None;
            }
            Some(json!({"task":task,"provider":pinned,"model":field(slot,"model")}))
        })
        .collect()
}

pub fn normalize_aux_effort(raw: &Value) -> Result<Value, u16> {
    if raw.is_null() {
        return Ok(Value::Null);
    }
    if !raw.is_string() {
        return Err(400);
    }
    let parsed = parse_reasoning_effort(raw).ok_or(400u16)?;
    Ok(if parsed["enabled"] == false {
        json!("none")
    } else {
        parsed["effort"].clone()
    })
}

const AUTH_FIELDS: &[&str] = &[
    "key_cmd",
    "keyCmd",
    "key_env",
    "keyEnv",
    "api_key",
    "apiKey",
    "api_key_env",
    "apiKeyEnv",
    "auth_token",
    "token",
    "headers",
    "extra_headers",
    "extraHeaders",
    "authorization",
    "credential",
    "credentials",
    "api_key_helper",
    "auth_header",
    "auth_type",
    "auth",
    "access_token",
    "refresh_token",
];
fn clear_route(slot: &mut Value) {
    if let Some(map) = slot.as_object_mut() {
        map.retain(|k, _| {
            !AUTH_FIELDS.contains(&k.as_str())
                && !matches!(
                    k.as_str(),
                    "base_url"
                        | "baseUrl"
                        | "api_mode"
                        | "apiMode"
                        | "transport"
                        | "endpoint"
                        | "api_base"
                        | "url"
                        | "api"
                )
        });
    }
}
fn replace_key(slot: &mut Value, reference: String) {
    let map = slot.as_object_mut().expect("assignment slot");
    map.retain(|k, _| !AUTH_FIELDS.contains(&k.as_str()));
    slot["api_key"] = json!(reference)
}

// Older profiles can carry camelCase fields or nested fallback routes.
// Refuse ambiguous references even when a row has no explicit URL.
fn conflicting_key_owner(value: &Value, name: &str, reference: &str, url: &str) -> bool {
    match value {
        Value::Array(rows) => rows
            .iter()
            .any(|v| conflicting_key_owner(v, name, reference, url)),
        Value::Object(map) => {
            let reads = ["key_env", "keyEnv", "api_key_env", "apiKeyEnv"]
                .iter()
                .any(|k| field(value, k) == name)
                || ["api_key", "apiKey"]
                    .iter()
                    .any(|k| field(value, k) == reference);
            if reads {
                let mut found = false;
                for k in ["base_url", "baseUrl", "url", "api"] {
                    let other = field(value, k);
                    if other.is_empty() {
                        continue;
                    }
                    found = true;
                    if other.trim_end_matches('/') != url.trim_end_matches('/') {
                        return true;
                    }
                }
                if !found {
                    return true;
                }
            }
            map.values()
                .any(|v| conflicting_key_owner(v, name, reference, url))
        }
        _ => false,
    }
}
#[derive(Default)]
struct Keys(BTreeMap<String, String>);
impl Keys {
    fn prepare(&mut self, cfg: &Value, name: String, key: &str, url: &str) -> Result<String, u16> {
        if is_preview(key)
            || key.contains('$')
            || is_env_reference(key)
            || normalize_env_value_for_write(&name, key).as_deref() != Ok(key)
        {
            return Err(400);
        }
        let reference = format!("${{{name}}}");
        if other_endpoint_reads(cfg, &name, url)
            || conflicting_key_owner(cfg, &name, &reference, url)
            || self.0.contains_key(&name)
        {
            return Err(409);
        }
        self.0.insert(name, key.into());
        Ok(reference)
    }
}

struct Assignment<'a> {
    provider: String,
    model: &'a str,
    url: &'a str,
    key: &'a str,
}
impl Assignment<'_> {
    fn auxiliary(
        &self,
        cfg: &mut Value,
        body: &Value,
        tasks: &[&str],
        keys: &mut Keys,
    ) -> Result<Value, u16> {
        let task = field(body, "task").to_ascii_lowercase();
        let reset = task == "__reset__";
        let effort = body
            .get("reasoning_effort")
            .map(normalize_aux_effort)
            .transpose()?;
        let targets = if reset || task.is_empty() {
            tasks.to_vec()
        } else if tasks.contains(&task.as_str()) {
            vec![task.as_str()]
        } else {
            return Err(400);
        };
        if !reset {
            if self.provider.is_empty() || (!self.key.is_empty() && self.url.is_empty()) {
                return Err(400);
            }
            if !self.url.is_empty() {
                if !ADOPTED_PROVIDERS.contains(&self.provider.as_str()) {
                    let entry = find_provider_entry(&cfg["providers"], &self.provider)
                        .ok_or(400u16)?
                        .1;
                    if entry_points_elsewhere(entry, self.url) {
                        return Err(400);
                    }
                }
                validate_endpoint(
                    if ADOPTED_PROVIDERS.contains(&self.provider.as_str()) {
                        &self.provider
                    } else {
                        "custom"
                    },
                    self.url,
                )
                .map_err(|_| 400u16)?;
            }
        }
        for &target in &targets {
            let reference = if reset || self.key.is_empty() {
                None
            } else {
                // This slot will stop reading its old credential. Other consumers
                // still block rebinding the same variable to a different endpoint.
                let old = section(section(cfg, "auxiliary"), target);
                old.as_object_mut()
                    .unwrap()
                    .retain(|k, _| !AUTH_FIELDS.contains(&k.as_str()));
                Some(keys.prepare(cfg, aux_api_key_env(target), self.key, self.url)?)
            };
            let slot = section(section(cfg, "auxiliary"), target);
            if reset {
                clear_route(slot);
                slot["provider"] = json!("auto");
                slot["model"] = json!("");
                slot.as_object_mut().unwrap().remove("reasoning_effort");
                continue;
            }
            let same = self.provider.eq_ignore_ascii_case(field(slot, "provider"));
            let old = field(slot, "base_url");
            let url = if self.url.is_empty() && (same || self.provider == "custom") {
                old
            } else {
                self.url
            }
            .to_string();
            if !same || entry_points_elsewhere(slot, &url) {
                clear_route(slot)
            }
            slot["provider"] = json!(self.provider);
            slot["model"] = json!(self.model);
            if !url.is_empty() {
                slot["base_url"] = json!(url)
            }
            if let Some(key) = reference {
                replace_key(slot, key)
            }
            match &effort {
                Some(Value::Null) if target == "voice_chat" => slot["reasoning_effort"] = json!(""),
                Some(Value::Null) => {
                    slot.as_object_mut().unwrap().remove("reasoning_effort");
                }
                Some(level) => slot["reasoning_effort"] = level.clone(),
                None => {}
            }
        }
        if reset {
            return Ok(json!({"ok":true,"scope":"auxiliary","reset":true}));
        }
        let mut reply = json!({"ok":true,"scope":"auxiliary","tasks":targets,"provider":self.provider,"model":self.model});
        if let Some(level) = effort {
            reply["reasoning_effort"] = level
        }
        Ok(reply)
    }

    fn main(
        &self,
        cfg: &mut Value,
        profile: &ModelProfile<'_>,
        tasks: &[&str],
        keys: &mut Keys,
    ) -> Result<Value, u16> {
        let provider = self.provider.as_str();
        if provider.is_empty() || self.model.is_empty() {
            return Err(400);
        }
        let entry = find_provider_entry(&cfg["providers"], provider)
            .map(|(_, v)| v)
            .or_else(|| {
                cfg["custom_providers"].as_array()?.iter().find(|row| {
                    super::web_routers::config_env::endpoint_id(field(row, "name")) == provider
                })
            })
            .unwrap_or(&Value::Null);
        let configured = ["base_url", "baseUrl", "url", "api"]
            .into_iter()
            .map(|k| field(entry, k))
            .find(|s| !s.is_empty())
            .unwrap_or("");
        let url = if self.url.is_empty() {
            configured
        } else {
            self.url
        }
        .to_string();
        let custom = provider == "custom";
        let named = !ADOPTED_PROVIDERS.contains(&provider);
        let backend = if named { "custom" } else { provider };
        let matches_entry =
            entry.is_object() && configured.trim_end_matches('/') == url.trim_end_matches('/');
        if (named && !matches_entry)
            || ((named || custom || !self.key.is_empty()) && url.is_empty())
        {
            return Err(400);
        }
        if !url.is_empty() {
            validate_endpoint(backend, &url).map_err(|_| 400u16)?
        }
        let mut catalog = if custom || named {
            vec![]
        } else {
            provider_model_ids(provider, &profile.catalog.manifest(false)?)
        };
        if matches_entry {
            catalog.extend(endpoint_models(entry))
        }
        // An explicit local endpoint has no remote catalogue in the offline host.
        if custom && !self.url.is_empty() {
            catalog.push(self.model.into())
        }
        if catalog.is_empty() {
            return Err(400);
        }
        let (_, model) =
            validated_main_model_selection(backend, self.model, Some(&url), &catalog, true)
                .map_err(|_| 400u16)?;
        let reference = if self.key.is_empty() {
            None
        } else {
            Some(keys.prepare(cfg, endpoint_api_key_env(&url), self.key, &url)?)
        };
        let mut slot = cfg["model"].clone();
        if !slot.is_object() {
            slot = json!({})
        }
        let changed = !field(&slot, "provider").eq_ignore_ascii_case(provider)
            || entry_points_elsewhere(&slot, &url);
        if changed {
            clear_route(&mut slot)
        }
        if changed || field(&slot, "default") != model {
            let map = slot.as_object_mut().unwrap();
            for k in [
                "context_length",
                "context_window",
                "contextLength",
                "max_context_tokens",
            ] {
                map.remove(k);
            }
        }
        slot["provider"] = json!(provider);
        slot["default"] = json!(model);
        if !url.is_empty() {
            slot["base_url"] = json!(url)
        }
        if let Some(key) = reference {
            replace_key(&mut slot, key)
        } else if changed && matches_entry {
            for (source, dest) in [
                ("key_env", "key_env"),
                ("keyEnv", "key_env"),
                ("api_key_env", "key_env"),
                ("apiKeyEnv", "key_env"),
                ("api_key", "api_key"),
                ("apiKey", "api_key"),
            ] {
                let value = field(entry, source);
                if !value.is_empty() && (dest == "key_env" || is_env_reference(value)) {
                    slot[dest] = json!(value);
                    break;
                }
            }
        }
        cfg["model"] = slot;
        Ok(
            json!({"ok":true,"scope":"main","provider":provider,"model":model,"base_url":url,"gateway_tools":[],"stale_aux":stale_aux_pins(cfg,provider,tasks)}),
        )
    }
}

/// Apply a validated dashboard body to a single profile. No I/O while holding
/// a settings lock. A concurrent save invalidates the snapshot on commit.
pub fn assign_model(profile: &ModelProfile<'_>, body: &Value) -> Result<Value, u16> {
    let scope = field(body, "scope").to_ascii_lowercase();
    if !matches!(scope.as_str(), "main" | "auxiliary") {
        return Err(400);
    }
    if !profile.catalog.compatible() {
        return Err(503);
    }
    let store = profile.settings;
    if store.managed() {
        return Err(409);
    }
    let before = store.load()?;
    if !before.is_object() {
        return Err(503);
    }
    let mut a = Assignment {
        provider: field(body, "provider").to_ascii_lowercase(),
        model: field(body, "model"),
        url: field(body, "base_url"),
        key: field(body, "api_key"),
    };
    if a.provider
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
        || a.model.chars().any(char::is_control)
    {
        return Err(400);
    }
    if a.provider == "local" && !a.url.is_empty() {
        a.provider = "custom".into()
    }
    if !a.model.is_empty() && body["confirm_expensive_model"] != true {
        let warnings =
            selection_warnings(a.model, Some(&a.provider), Some(a.url), &before, None, None);
        if let Some(w) = combined_selection_warning(&warnings) {
            return Ok(
                json!({"ok":false,"scope":scope,"provider":a.provider,"model":a.model,"confirm_required":true,"confirm_message":w.message}),
            );
        }
    }
    let plugins = profile.catalog.plugins();
    let tasks = assignment_tasks(&plugins);
    let mut next = before.clone();
    let mut keys = Keys::default();
    let reply = if scope == "main" {
        a.main(&mut next, profile, &tasks, &mut keys)?
    } else {
        a.auxiliary(&mut next, body, &tasks, &mut keys)?
    };
    if next != before || !keys.0.is_empty() {
        store.replace_with_keys(&before, &next, &keys.0)?
    }
    Ok(reply)
}
use super::{
    config::is_secret_config_key, config_store::merge_user_config, web_models::valid_unset,
};

/// Host grants exact leaf paths, never a prefix. Dotted personality names
/// stay one segment. Route changes belong to the model assignment API.
pub trait ConfigPolicy {
    fn writable(&self, path: &[&str], value: &Value) -> bool;
    fn locked(&self, _path: &[&str]) -> bool {
        false
    }
    fn options(&self, _field: &str) -> Vec<String> {
        vec![]
    }
    fn approvals_changed(&self) {}
    fn egress_status(&self) -> Result<String, u16> {
        Err(503)
    }
}
fn sensitive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase().replace(['-', '_'], "");
    is_secret_config_key(name)
        || matches!(
            lower.as_str(),
            "apikey"
                | "auth"
                | "authorization"
                | "accesstoken"
                | "refreshtoken"
                | "privatekey"
                | "clientsecret"
                | "headers"
                | "extraheaders"
                | "credentials"
                | "env"
                | "environment"
                | "cookies"
                | "cookie"
                | "password"
                | "secret"
                | "token"
        )
}
fn visible(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !key.starts_with('_'))
                .map(|(key, v)| {
                    let view = if sensitive(key) && !v.is_null() && v != "" {
                        json!("«redacted:***»")
                    } else {
                        visible(v)
                    };
                    (key.clone(), view)
                })
                .collect(),
        ),
        Value::Array(rows) => Value::Array(rows.iter().map(visible).collect()),
        Value::String(s)
            if s.contains("://")
                && s.split_once("://")
                    .is_some_and(|(_, rest)| rest.contains(['@', '?', '#'])) =>
        {
            json!("«redacted:***»")
        }
        _ => value.clone(),
    }
}

pub fn config_for_web(raw: &Value, defaults: Option<&Value>) -> Result<Value, u16> {
    if !raw.is_object() {
        return Err(503);
    }
    let mut out = if let Some(d) = defaults {
        merge_user_config(d, raw.clone())
    } else {
        raw.clone()
    };
    let model = &out["model"];
    let length = model["context_length"].as_u64().unwrap_or(0);
    if model.is_object() {
        out["model"] = json!(model
            .get("default")
            .or_else(|| model.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default())
    }
    out["model_context_length"] = json!(length);
    Ok(visible(&out))
}

pub fn schema_for_profile(policy: &dyn ConfigPolicy) -> Value {
    let mut result = default_schema();
    for name in [
        "terminal.backend",
        "memory.provider",
        "context.engine",
        "voice.provider",
        "stt.provider",
        "tts.provider",
    ] {
        let choices = policy.options(name);
        if choices.is_empty() {
            continue;
        }
        let f = section(&mut result["fields"], name);
        let mut ids = f["options"].as_array().cloned().unwrap_or_default();
        for choice in choices {
            let id = choice.trim();
            if !id.is_empty() && !id.chars().any(char::is_control) && !ids.iter().any(|v| v == id) {
                ids.push(json!(id))
            }
        }
        if !ids.is_empty() {
            f["options"] = json!(ids);
            f["type"] = json!("select");
            if f.get("category").is_none() {
                f["category"] = json!(name.split('.').next().unwrap_or_default())
            }
        }
    }
    result
}

fn require_edit(policy: &dyn ConfigPolicy, path: &[&str], value: &Value) -> Result<(), u16> {
    if (1..=path.len()).any(|i| policy.locked(&path[..i])) {
        return Err(409);
    }
    if !policy.writable(path, value) {
        return Err(403);
    }
    Ok(())
}
fn remove_personality(
    next: &mut Value,
    path: &Value,
    policy: &dyn ConfigPolicy,
) -> Result<(), u16> {
    if !valid_unset(path) {
        return Err(422);
    }
    let parts: Vec<_> = path
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    require_edit(policy, &parts, &Value::Null)?;
    let (key, parents) = parts.split_last().unwrap();
    let mut node = next;
    for part in parents {
        let Some(child) = node.get_mut(*part) else {
            return Ok(());
        };
        node = child
    }
    if let Some(map) = node.as_object_mut() {
        map.remove(*key);
    }
    Ok(())
}

fn context_override(next: &mut Value, value: &Value, policy: &dyn ConfigPolicy) -> Result<(), u16> {
    let length = value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .ok_or(400u16)?;
    if next["model"]["context_length"].as_u64().unwrap_or(0) == length {
        return Ok(());
    }
    require_edit(policy, &["model", "context_length"], &json!(length))?;
    if !next["model"].is_object() {
        let name = next["model"].as_str().unwrap_or_default().to_owned();
        next["model"] = json!({"default":name})
    }
    if length == 0 {
        next["model"]
            .as_object_mut()
            .unwrap()
            .remove("context_length");
    } else {
        next["model"]["context_length"] = json!(length)
    }
    Ok(())
}

fn patch_fields<'a>(
    node: &mut Value,
    patch: &'a Value,
    shown: &Value,
    defaults: &Value,
    path: &mut Vec<&'a str>,
    policy: &dyn ConfigPolicy,
    preserve_language: bool,
) -> Result<(), u16> {
    for (key, value) in patch.as_object().ok_or(422u16)? {
        path.push(key);
        let language = path.as_slice() == ["display", "language"] && preserve_language;
        if path.len() == 1 && key == "_model_meta" {
            path.pop();
            continue;
        }
        if shown.get(key) == Some(value)
            && !language
            && !(preserve_language && path.as_slice() == ["display"])
        {
            path.pop();
            continue;
        }
        if key.starts_with('_')
            || key.trim().is_empty()
            || key.chars().any(char::is_control)
            || sensitive(key)
        {
            return Err(403);
        }
        if path.as_slice() == ["model_context_length"] {
            context_override(node, value, policy)?;
        } else if path.len() == 1
            && matches!(
                key.as_str(),
                "model"
                    | "providers"
                    | "custom_providers"
                    | "auxiliary"
                    | "delegation"
                    | "fallback_providers"
                    | "fallback_model"
            )
        {
            return Err(409);
        } else if value.is_object() {
            if node
                .get(key)
                .is_some_and(|v| !v.is_object() && !v.is_null())
            {
                return Err(400);
            }
            let mut child = node
                .get(key)
                .cloned()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            patch_fields(
                &mut child,
                value,
                &shown[key],
                &defaults[key],
                path,
                policy,
                preserve_language,
            )?;
            if node[key].is_object() || child.as_object().is_some_and(|m| !m.is_empty()) {
                node[key] = child
            }
        } else {
            if node[key].is_object()
                || (node[key].is_array() && visible(&node[key]) != node[key])
                || value.is_array()
                    && value
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v.is_array() || v.is_object())
            {
                return Err(400);
            }
            if value.as_str().is_some_and(is_preview)
                || value
                    .as_array()
                    .is_some_and(|a| a.iter().filter_map(Value::as_str).any(is_preview))
                || visible(value) != *value
            {
                return Err(400);
            }
            require_edit(policy, path, value)?;
            if !language && defaults.get(key) == Some(value) {
                node.as_object_mut().ok_or(503u16)?.remove(key);
            } else {
                node[key] = value.clone()
            }
        }
        path.pop();
    }
    Ok(())
}

/// Prepare the entire replacement before attempting a single compare-and-swap.
pub fn merge_web_config(
    raw: &Value,
    defaults: &Value,
    body: &Value,
    policy: &dyn ConfigPolicy,
    preserve_language: bool,
) -> Result<Value, u16> {
    if !raw.is_object() {
        return Err(503);
    }
    let mut next = raw.clone();
    if let Some(paths) = body.get("unset") {
        for path in paths.as_array().ok_or(422u16)? {
            remove_personality(&mut next, path, policy)?
        }
    }
    let shown = config_for_web(&next, Some(defaults))?;
    patch_fields(
        &mut next,
        &body["config"],
        &shown,
        defaults,
        &mut vec![],
        policy,
        preserve_language,
    )?;
    Ok(next)
}
