use serde_json::Value;
pub fn string_list(value: &Value) -> Vec<String> {
    if !value.is_array() {
        return Vec::new();
    }
    super::web_server_cron::string_list(value, true).unwrap_or_default()
}
pub fn provider_schema(fields: &Value) -> Vec<&Value> {
    fields
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item.is_object())
        .collect()
}

crate::hermes_cli::config::readers! {
    Cfg {
        memory,
        plugins,
    }
    MemoryCfg {
        provider_config,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Field {
        default_field ["default"] => "",
        options => [],
        required,
        when,
    }
    Manifest {
        external_dependencies || [],
        requires_env,
    }
    Raw {
        choices,
        description || "",
        env_var || "",
        kind,
        label,
        maximum,
        minimum,
        options || [],
        placeholder || "",
        required => false,
        step,
        type_field ["type"] || "",
        url || "",
        when,
    }
}

crate::native::inputs::required! {
    Field {
        key,
        kind,
    }
    Opt {
        value,
    }
    Row {
        available,
        missing,
        name,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Raw {
        choices_or_options ["choices", "options"],
        kind_or_type ["kind", "type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        memory,
        plugins,
    }
    Dep {
        check || "",
        install || "",
    }
    Field {
        env_key ["_env_key"],
    }
    Mem {
        provider,
    }
    MemoryCfg {
        provider_config,
    }
    Raw {
        key || "",
    }
    Setup {
        dependencies_installed => true,
        external_dependencies || [],
    }
}

crate::native::inputs::assign! {
    Setup {
        set_dependencies_installed ["dependencies_installed"],
    }
}

crate::native::inputs::checks! {
    Field {
        has_required ["required"] truthy,
    }
}

crate::native::inputs::normalized! {
    Dep {
        check_strip ["check"] trim true true => "",
        install_strip ["install"] trim true true => "",
    }
    Raw {
        key_strip ["key"] trim true true => "",
        type_field_strip_lower ["type"] trim_lower false true => "",
    }
}

use serde_json::json;
use std::collections::BTreeMap;
pub fn title(name: &str) -> String {
    name.split(['_', '-', ' '])
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut chars = s.chars();
            format!(
                "{}{}",
                chars.next().unwrap().to_uppercase(),
                chars.as_str().to_lowercase()
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn stringify(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
pub fn coerce_bool(value: &Value, default: bool) -> Result<bool, u16> {
    match value {
        Value::Bool(b) => Ok(*b),
        Value::Null => Ok(default),
        Value::Number(n) => Ok(n.as_f64() != Some(0.0)),
        Value::String(s) if s.is_empty() => Ok(default),
        Value::String(s) => crate::utils::booleans::parse_bool_token(s).ok_or(400),
        _ => Err(400),
    }
}
fn field_kind(raw: &Value, options: &[Value]) -> &'static str {
    let hint = raw["kind"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| raw["type"].as_str())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let default = &raw["default"];
    if raw["secret"] == true || hint == "secret" {
        "secret"
    } else if !options.is_empty() {
        "select"
    } else if matches!(hint.as_str(), "boolean" | "bool") || default.is_boolean() {
        "boolean"
    } else if matches!(hint.as_str(), "integer" | "int") || default.is_i64() || default.is_u64() {
        "integer"
    } else if matches!(hint.as_str(), "float" | "number") || default.is_f64() {
        "number"
    } else {
        "text"
    }
}
fn options(raw: &Value) -> Vec<Value> {
    raw["choices"].as_array().filter(|a|!a.is_empty()).or_else(||raw["options"].as_array()).into_iter().flatten().map(|o|{
 let v=if o.is_object(){stringify(&o["value"])}else{stringify(o)};
 json!({"value":v,"label":o["label"].as_str().unwrap_or(&v),"description":o["description"].as_str().unwrap_or_default()})
 }).collect()
}
pub fn normalize_schema(schema: &Value) -> Vec<Value> {
    provider_schema(schema).into_iter().filter_map(|raw|{
 let key=raw["key"].as_str()?.trim();
 if key.is_empty(){return None}
 let options=options(raw);
 let mut field=json!({"key":key,"label":raw["label"].as_str().filter(|s|!s.is_empty()).map(str::to_owned).unwrap_or_else(||title(key)),
 "kind":field_kind(raw,&options),"options":options,"required":raw["required"]==true,
 "default":raw.get("default").cloned().unwrap_or(json!("")),
 "when":raw["when"].as_object(),"_env_key":raw["env_var"].as_str().filter(|s|!s.is_empty())});
 for key in ["url","description","placeholder"]{field[key]=raw[key].as_str().unwrap_or_default().into()}
 for key in ["minimum","maximum","step"]{field[key]=raw[key].clone()}
 Some(field)
 }).collect()
}
pub fn existing_values(name: &str, legacy: &Value, flat: &Value, config: &Value) -> Value {
    let mut data = serde_json::Map::new();
    let memory = &config["memory"];
    for source in [&memory["provider_config"], legacy, flat, &memory[name]] {
        if let Some(map) = source.as_object() {
            data.extend(map.clone())
        }
    }
    if name == "holographic" {
        if let Some(map) = config["plugins"]["hermes-memory-store"].as_object() {
            data.extend(map.clone())
        }
    }
    Value::Object(data)
}
pub fn allowed(field: &Value, v: &str) -> bool {
    field["options"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|o| o["value"] == v)
}
pub fn default_value(field: &Value) -> Result<Value, u16> {
    if field["kind"] == "boolean" {
        Ok(coerce_bool(&field["default"], false)?.into())
    } else {
        Ok(field.get("default").cloned().unwrap_or(json!("")))
    }
}
pub fn field_value(
    field: &Value,
    data: &Value,
    env: &BTreeMap<String, String>,
) -> Result<Value, u16> {
    let kind = &field["kind"];
    if kind == "secret" {
        return Ok(json!(""));
    }
    let key = field["key"].as_str().ok_or(400u16)?;
    let fallback = default_value(field)?;
    let value = if !data[key].is_null() && data[key] != "" {
        data[key].clone()
    } else if let Some(s) = field["_env_key"]
        .as_str()
        .and_then(|k| env.get(k))
        .filter(|s| !s.is_empty())
    {
        json!(s)
    } else {
        fallback.clone()
    };
    if kind == "boolean" {
        return Ok(coerce_bool(&value, false)?.into());
    }
    let text = stringify(&value);
    if kind == "select" && !allowed(field, &text) {
        return Ok(stringify(&fallback).into());
    }
    Ok(text.into())
}
pub fn field_visible(
    field: &Value,
    data: &Value,
    env: &BTreeMap<String, String>,
    fields: &[Value],
) -> Result<bool, u16> {
    if let Some(deps) = field["when"].as_object() {
        for (k, expected) in deps {
            let actual = if let Some(dep) = fields.iter().find(|d| d["key"] == *k) {
                field_value(dep, data, env)?
            } else {
                data[k].clone()
            };
            if stringify(&actual) != stringify(expected) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub fn normalize_provider(name: &str) -> &str {
    if crate::agent::memory_provider::is_core_memory_provider(name) {
        ""
    } else {
        name.trim()
    }
}
#[derive(Default)]
pub struct ProviderInfo {
    pub description: String,
    pub available: bool,
    pub parked: bool,
    pub setup: Value,
    pub schema: Value,
    pub data: Value,
    pub env: BTreeMap<String, String>,
}
impl ProviderInfo {
    pub fn configured(&self) -> Result<bool, u16> {
        let fields = normalize_schema(&self.schema);
        for f in &fields {
            if f["required"] != true || !field_visible(f, &self.data, &self.env, &fields)? {
                continue;
            }
            if f["kind"] == "secret" {
                let key = f["key"].as_str().ok_or(400u16)?;
                let present = f["_env_key"]
                    .as_str()
                    .and_then(|k| self.env.get(k))
                    .is_some_and(|s| !s.is_empty());
                if !present && self.data[key].as_str().is_none_or(str::is_empty) {
                    return Ok(false);
                }
            } else {
                let value = field_value(f, &self.data, &self.env)?;
                if value.is_null() || value == "" {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
    pub fn status(&self, configured: bool) -> &'static str {
        if self.parked || self.setup["dependencies_installed"] == false {
            "unavailable"
        } else if !configured || (!self.available && !normalize_schema(&self.schema).is_empty()) {
            "needs_config"
        } else if self.available {
            "ready"
        } else {
            "unavailable"
        }
    }
    pub fn ready(&self) -> bool {
        self.status(self.configured().unwrap_or(false)) == "ready"
    }
}
pub fn discover_statuses(active: &str, providers: &BTreeMap<String, ProviderInfo>) -> Vec<Value> {
    let mut discovered = BTreeMap::new();
    for (name, p) in providers {
        let configured = p.configured().unwrap_or(false);
        discovered.insert(name.as_str(),json!({"name":name,"description":p.description,"available":p.available,"configured":configured,"status":p.status(configured),"setup":p.setup}));
    }
    let selected = normalize_provider(active);
    if !selected.is_empty() {
        discovered.entry(selected).or_insert_with(||json!({"name":selected,"description":"Configured provider was not found.","available":false,"configured":false,"status":"missing","setup":{}}));
    }
    discovered.into_values().collect()
}
