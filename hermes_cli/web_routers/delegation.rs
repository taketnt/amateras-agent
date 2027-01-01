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

use super::_common::{
    edit_settings, is_preview, public_settings, section, settings_owner, ProfileSettings,
};
use crate::{
    agent::{
        delegation_backends::{list_backends, BackendSelection},
        delegation_provider::ROUTE_KEYS,
        delegation_registry::{configured_backend, Registry, DEFAULT_BACKEND},
        fast_mode::parse_exact_service_tier,
    },
    amateras_constants::parse_reasoning_effort,
    hermes_cli::{
        web_deps::{Host, Invocation},
        web_models,
        web_server_sessions::Response,
    },
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
const TEXT_FIELDS: &[&str] = &[
    "name",
    "description",
    "provider",
    "model",
    "base_url",
    "api_mode",
];
fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}
fn items<'a>(row: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    row[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.is_object())
}
fn restore(row: &mut Value, old: &Value) -> Result<(), u16> {
    match row {
        Value::Object(fields) => {
            let changed = ["provider", "base_url"].iter().any(|k| {
                text(old, k)
                    != fields
                        .get(*k)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
            });
            for (key, value) in fields {
                if crate::hermes_cli::config::is_secret_config_key(key)
                    && value.as_str().is_some_and(|s| is_preview(s.trim()))
                {
                    if changed {
                        return Err(409);
                    }
                    *value = old[key]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or(409u16)?
                        .into();
                } else {
                    restore(value, if changed { &Value::Null } else { &old[key] })?
                }
            }
        }
        Value::Array(list) => {
            for (i, v) in list.iter_mut().enumerate() {
                restore(v, &old[i])?
            }
        }
        _ => {}
    }
    Ok(())
}
fn clean_option(entry: &Value, stored: &BTreeMap<&str, &Value>, declared: &[&str]) -> Response {
    let mut row = json!({});
    for &key in TEXT_FIELDS {
        let value = text(entry, key);
        if !value.is_empty() {
            row[key] = value.into()
        }
    }
    if ["name", "description", "model"]
        .iter()
        .any(|k| row[*k].is_null())
        || row["provider"].is_null() && row["base_url"].is_null()
    {
        return Err(400);
    }
    let old = stored
        .get(text(entry, "original_name"))
        .or_else(|| stored.get(text(entry, "name")))
        .copied()
        .unwrap_or(&Value::Null);
    let effort = text(entry, "reasoning_effort");
    if !effort.is_empty() {
        parse_reasoning_effort(&Value::from(effort)).ok_or(400u16)?;
        row["reasoning_effort"] = effort.into();
    }
    let tier = text(entry, "service_tier");
    if !tier.is_empty() {
        if !matches!(
            parse_exact_service_tier(tier),
            Ok("" | "priority" | "ultrafast")
        ) {
            return Err(400);
        }
        row["service_tier"] = tier.into()
    }
    if entry["fallback_providers"].is_array() {
        row["fallback_providers"] = entry["fallback_providers"].clone()
    }
    for k in [
        "profile",
        "label",
        "instructions",
        "toolsets",
        "request_overrides",
    ] {
        let value = &entry[k];
        if !(value.is_null()
            || value == ""
            || value.as_array().is_some_and(Vec::is_empty)
            || value.as_object().is_some_and(serde_json::Map::is_empty))
        {
            row[k] = value.clone()
        }
    }
    let shown = public_settings(old);
    for (key, value) in entry.as_object().ok_or(422u16)? {
        let k = key.as_str();
        if !TEXT_FIELDS.contains(&k)
            && !ROUTE_KEYS.contains(&k)
            && !matches!(
                k,
                "request_overrides" | "api_key" | "original_name" | "fallback_providers"
            )
            && (declared.contains(&k) || old.get(k) == Some(value) || shown.get(k) == Some(value))
        {
            row[k] = value.clone()
        }
    }
    let key = text(entry, "api_key");
    if !key.is_empty() {
        row["api_key"] = key.into()
    }
    restore(&mut row, old)?;
    Ok(row)
}
fn validate_block(body: &Value, key: &str, rows: Vec<Value>) -> Response {
    let mut names = BTreeSet::new();
    for row in &rows {
        let name = text(row, "name");
        if name.is_empty() || !names.insert(name) {
            return Err(400);
        }
    }
    let default = text(body, "default");
    if !default.is_empty() && !names.contains(default) {
        return Err(400);
    }
    let mut block = json!({});
    block[key] = rows.into();
    if !default.is_empty() {
        block["default"] = default.into()
    }
    Ok(block)
}
pub fn model_routes(current: &Value, body: &Value, declared: &[&str]) -> Response {
    web_models::validate("DelegationModelMapUpdate", body).map_err(|_| 422u16)?;
    let stored = items(current, "options")
        .map(|v| (text(v, "name"), v))
        .filter(|(s, _)| !s.is_empty())
        .collect();
    let rows = items(body, "options")
        .map(|v| clean_option(v, &stored, declared))
        .collect::<Result<_, _>>()?;
    validate_block(body, "options", rows)
}
pub fn profile_routes(known: &[String], body: &Value) -> Response {
    web_models::validate("DelegationProfileRoutesUpdate", body).map_err(|_| 422u16)?;
    let mut rows = Vec::new();
    for entry in items(body, "profiles") {
        let name = text(entry, "name");
        if !known.iter().any(|s| s == name) {
            return Err(400);
        }
        let mut row = json!({"name":name});
        let description = text(entry, "description");
        if !description.is_empty() {
            row["description"] = description.into()
        }
        rows.push(row)
    }
    validate_block(body, "profiles", rows)
}
fn display(block: &Value, key: &str) -> Value {
    let rows = items(block, key).map(public_settings).collect::<Vec<_>>();
    let mut result = json!({"default":block["default"].as_str().filter(|s|!s.is_empty())});
    result[key] = rows.into();
    result
}

pub struct DelegationProfile<'a> {
    pub registry: &'a Registry,
    pub settings: &'a dyn ProfileSettings,
    pub profiles: Vec<String>,
}
impl DelegationProfile<'_> {
    pub fn routing(&self) -> Response {
        let config = self.settings.load()?;
        let section = &config["delegation"];
        let configured = configured_backend(section);
        let blocked = self.registry.backend_status(&configured).err();
        let backends=list_backends(self.registry).into_iter().map(|b|json!({"name":b.name,"label":b.label,"description":b.description,"available":b.available,"reason":b.reason,"route_keys":b.route_keys,"builtin":b.name==DEFAULT_BACKEND})).collect::<Vec<_>>();
        let blocks = &section["backends"];
        Ok(
            json!({"configured":configured,"blocked_reason":blocked,"backends":backends,"profiles":self.profiles,
 "model_map":display(&blocks["model_map"],"options"),"profile_routes":display(&blocks["profile_routes"],"profiles")}),
        )
    }
    fn write(&self, op: &str, body: &Value) -> Response {
        edit_settings(self.settings, |config| {
            let delegation = section(config, "delegation");
            if op == "select_delegation_backend" {
                let name = configured_backend(body);
                BackendSelection::default()
                    .set_global_backend(self.registry, &name, None, false, |key| {
                        delegation["backend"] = key.into();
                        Ok(())
                    })
                    .map_err(|_| 400u16)?;
                return Ok(json!({"ok":true,"backend":name}));
            }
            let blocks = section(delegation, "backends");
            let (key, field, block) = match op {
                "save_model_routes" => {
                    let declared = self
                        .registry
                        .get("model_map")
                        .map(|p| p.route_keys())
                        .unwrap_or_default();
                    (
                        "model_map",
                        "options",
                        model_routes(&blocks["model_map"], body, declared)?,
                    )
                }
                "save_profile_routes" => (
                    "profile_routes",
                    "profiles",
                    profile_routes(&self.profiles, body)?,
                ),
                _ => return Err(403),
            };
            let mut response = json!({"ok":true});
            response[key] = display(&block, field);
            blocks[key] = block;
            Ok(response)
        })
    }
}
pub struct Delegation<'a> {
    pub profiles: BTreeMap<String, DelegationProfile<'a>>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl Host for Delegation<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "get_delegation_routing") => true,
                (
                    "PUT",
                    "select_delegation_backend" | "save_model_routes" | "save_profile_routes",
                ) => self.writable,
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Response {
        if !self.authorize(&call) {
            return Err(403);
        }
        call.arguments()?;
        let p = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let op = call.request.route.operation;
        if op == "get_delegation_routing" {
            p.routing()
        } else {
            p.write(op, call.json.ok_or(422u16)?)
        }
    }
}
