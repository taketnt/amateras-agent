use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "GET",
        "/api/memory/providers/{name}/config",
        "get_memory_provider_config",
    )
    .router("memory_providers")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("surface", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/memory/providers/{name}/setup",
        "setup_memory_provider",
    )
    .router("memory_providers")
    .body("MemoryProviderSetupRequest", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/memory/providers/{name}/config",
        "update_memory_provider_config",
    )
    .router("memory_providers")
    .body("MemoryProviderConfigUpdate", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("surface", Kind::Str, false),
        Param::new("profile", Kind::Str, false),
    ]),
];

crate::hermes_cli::config::readers! {
    Config {
        memory,
    }
    MemoryConfig {
        provider,
    }
}

crate::native::patterns::compiled!(
    MEMORY_PROVIDER_NAME_PATTERN,
    r#"\A(?:^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$)\z"#
);

crate::native::inputs::fields! {
    Kwargs {
        shell,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Field {
        maximum,
        minimum,
        options => [],
        url => "",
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
    Result {
        status,
    }
    Row {
        name,
    }
    Setup {
        external_dependencies,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        memory,
    }
    Dep {
        check || "",
        install || "",
        name || "dependency",
    }
    Field {
        env_key ["_env_key"],
    }
    MemoryConfig {
        provider,
    }
    Stored {
        placeholders || {},
        values || {},
    }
}

crate::native::inputs::assign! {
    Entry {
        set_is_set ["is_set"],
        set_options ["options"],
        set_placeholder ["placeholder"],
        set_value ["value"],
    }
    MemoryConfig {
        set_provider ["provider"],
    }
}

use super::_common::{is_preview, settings_owner};
use crate::hermes_cli::{
    config_credential_values::normalize_env_value_for_write,
    config_env_routing::valid_name,
    web_deps::{Host, Invocation},
    web_server_memory::{
        allowed, coerce_bool, default_value, field_value, field_visible, normalize_schema,
        stringify, title,
    },
    web_server_sessions::Response as Reply,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Native,
    Flat,
    Provider,
    Unsupported,
}
pub struct Panel {
    pub name: String,
    pub label: String,
    pub docs_url: String,
    pub storage: Storage,
    pub fields: Vec<Value>,
    pub setup: Value,
}
#[derive(Default)]
pub struct Snapshot {
    pub data: Value,
    pub placeholders: Value,
    pub env: BTreeMap<String, String>,
}
/// Secrets never appear in a response or in the flat settings object.
#[derive(Default)]
pub struct Changes {
    pub fields: BTreeMap<String, Value>,
    pub env: BTreeMap<String, String>,
    pub provider_secrets: BTreeMap<String, String>,
}
impl Changes {
    pub fn merge(&self, previous: &Value) -> Reply {
        let mut result = match previous {
            Value::Null => serde_json::Map::new(),
            Value::Object(m) => m.clone(),
            _ => return Err(409),
        };
        for (key, value) in &self.fields {
            if value.is_null() {
                result.remove(key);
            } else {
                result.insert(key.clone(), value.clone());
            }
        }
        Ok(Value::Object(result))
    }
}
fn number(field: &Value, raw: &Value, integer: bool) -> Reply {
    let n = match raw {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|n| n.is_finite())
    .ok_or(400u16)?;
    if field["minimum"].as_f64().is_some_and(|m| n < m)
        || field["maximum"].as_f64().is_some_and(|m| n > m)
    {
        return Err(400);
    }
    if integer {
        if n.fract() != 0.0 || n < i64::MIN as f64 || n >= -(i64::MIN as f64) {
            return Err(400);
        }
        return Ok((n as i64).into());
    }
    Ok(n.into())
}
pub fn coerce_native(field: &Value, raw: &Value) -> Reply {
    let fallback = default_value(field)?;
    let value = if raw.is_null() || raw == "" {
        &fallback
    } else {
        raw
    };
    match field["kind"].as_str() {
        Some("boolean") => Ok(coerce_bool(value, false)?.into()),
        Some("integer") => number(field, value, true),
        Some("number") => number(field, value, false),
        Some("select") => {
            let s = stringify(value);
            let s = s.trim();
            if allowed(field, s) {
                Ok(s.into())
            } else {
                Err(400)
            }
        }
        _ => {
            let s = stringify(value);
            let s = s.trim();
            if s.is_empty() {
                Ok(fallback)
            } else {
                Ok(s.into())
            }
        }
    }
}
pub fn coerce_declared(field: &Value, raw: &Value) -> Reply {
    let s = stringify(raw);
    let s = s.trim();
    match field["kind"].as_str() {
        Some("select") => coerce_native(field, &json!(s)),
        Some("bool") => Ok(crate::utils::booleans::parse_bool_token(s)
            .unwrap_or(false)
            .into()),
        _ if s.is_empty() => Ok(Value::Null),
        Some("number") => {
            let n = number(field, &json!(s), false)?;
            if n.as_f64().is_some_and(|n| n.fract() == 0.0) {
                number(field, &json!(s), true)
            } else {
                Ok(n)
            }
        }
        Some("json") => {
            let v: Value = serde_json::from_str(s).map_err(|_| 400u16)?;
            if v.is_object() || v.is_array() {
                Ok(v)
            } else {
                Err(400)
            }
        }
        _ => Ok(s.into()),
    }
}
fn names<'a>(field: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    field[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}
fn secret(f: &Value) -> bool {
    f["kind"] == "secret" || f["is_secret"] == true || f["secret"] == true
}
fn env_key(f: &Value) -> Option<&str> {
    f["_env_key"]
        .as_str()
        .or_else(|| f["env_key"].as_str())
        .filter(|s| !s.is_empty())
}

impl Panel {
    pub fn native(name: &str, schema: &Value, setup: Value) -> Self {
        Self {
            name: name.into(),
            label: title(name),
            storage: Storage::Native,
            fields: normalize_schema(schema),
            docs_url: String::new(),
            setup,
        }
    }
    fn validate(&self) -> Result<(), u16> {
        let mut keys = BTreeSet::new();
        for field in &self.fields {
            let key = field["key"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or(400u16)?;
            if !keys.insert(key) {
                return Err(400);
            }
        }
        Ok(())
    }
    fn display(&self, f: &Value, s: &Snapshot) -> Reply {
        let k = f["key"].as_str().ok_or(400u16)?;
        let native = self.storage == Storage::Native;
        let mut row = json!({});
        for key in [
            "key",
            "label",
            "kind",
            "description",
            "placeholder",
            "options",
        ] {
            row[key] = f[key].clone()
        }
        if native {
            for key in ["url", "required", "when", "minimum", "maximum", "step"] {
                row[key] = f[key].clone()
            }
        } else {
            for key in ["inline", "group", "info"] {
                row[key] = f[key].clone()
            }
            if row["placeholder"].as_str().is_none_or(str::is_empty) {
                if let Some(v) = s.placeholders[k].as_str() {
                    row["placeholder"] = v.into()
                }
            }
        }
        let stored = std::iter::once(k)
            .chain(names(f, "aliases"))
            .map(|key| &s.data[key])
            .find(|v| !v.is_null());
        let fallback = names(f, "env_fallbacks")
            .filter_map(|key| s.env.get(key))
            .find(|s| !s.is_empty());
        if secret(f) {
            row["value"] = "".into();
            row["is_set"] = (env_key(f)
                .and_then(|key| s.env.get(key))
                .is_some_and(|s| !s.is_empty())
                || fallback.is_some()
                || stored.is_some_and(|v| !stringify(v).is_empty()))
            .into();
        } else if native {
            let v = field_value(f, &s.data, &s.env)?;
            row["is_set"] = (!v.is_null() && v != "").into();
            row["value"] = v;
        } else {
            let raw = stored.cloned().or_else(|| fallback.map(|v| json!(v)));
            let mut rendered = match raw.as_ref() {
                None => stringify(&f["default"]),
                Some(v) if f["kind"] == "bool" => {
                    coerce_bool(v, false).unwrap_or(false).to_string()
                }
                Some(v) => stringify(v),
            };
            if f["kind"] == "select" && !allowed(f, &rendered) {
                rendered = stringify(&f["default"])
            }
            row["is_set"] = if self.storage == Storage::Provider {
                raw.is_some()
            } else {
                !rendered.is_empty()
            }
            .into();
            row["value"] = rendered.into();
        }
        Ok(row)
    }
    pub fn payload(&self, s: &Snapshot) -> Reply {
        let fields = if self.storage == Storage::Unsupported {
            Vec::new()
        } else {
            self.validate()?;
            self.fields
                .iter()
                .map(|f| self.display(f, s))
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut out = json!({"name":self.name,"label":self.label,"fields":fields});
        if self.storage == Storage::Native {
            out["setup"] = self.setup.clone()
        } else {
            out["docs_url"] = self.docs_url.clone().into()
        }
        Ok(out)
    }
    pub fn changes(&self, s: &Snapshot, input: &Value) -> Result<Changes, u16> {
        if self.storage == Storage::Unsupported {
            return Err(400);
        }
        self.validate()?;
        let mut changes = Changes::default();
        let mut data = if s.data.is_object() {
            s.data.clone()
        } else {
            json!({})
        };
        for f in &self.fields {
            let k = f["key"].as_str().ok_or(400u16)?;
            let native = self.storage == Storage::Native;
            if native && !field_visible(f, &data, &s.env, &self.fields)? {
                continue;
            }
            if secret(f) {
                let Some(v) = input.get(k).filter(|v| !v.is_null()) else {
                    continue;
                };
                let value = v.as_str().ok_or(400u16)?.trim();
                if value.is_empty() {
                    continue;
                }
                if is_preview(value) || value.contains(['\0', '\n', '\r']) {
                    return Err(400);
                }
                if let Some(key) = env_key(f) {
                    if !valid_name(key) {
                        return Err(400);
                    }
                    let clean = normalize_env_value_for_write(key, value).map_err(|_| 400u16)?;
                    if clean.is_empty() || changes.env.insert(key.into(), clean).is_some() {
                        return Err(400);
                    }
                }
                if self.storage == Storage::Provider {
                    changes.provider_secrets.insert(k.into(), value.into());
                }
                continue;
            }
            if native {
                let raw = input.get(k).unwrap_or(&data[k]);
                let value = coerce_native(f, raw)?;
                data[k] = value.clone();
                changes.fields.insert(k.into(), value);
            } else if let Some(raw) = input.get(k) {
                let value = coerce_declared(f, raw)?;
                if self.storage == Storage::Flat && value.is_null() {
                    for alias in names(f, "aliases") {
                        changes.fields.insert(alias.into(), Value::Null);
                    }
                }
                changes.fields.insert(k.into(), value);
            }
        }
        Ok(changes)
    }
}

/// The host retains its profile lock until this transaction drops.
pub trait ProviderTransaction {
    fn panel(&self, name: &str, declared: bool) -> Result<Option<Panel>, u16>;
    fn read(&self, panel: &Panel) -> Result<Snapshot, u16>;
    fn setup_info(&self, _name: &str) -> Value {
        json!({})
    }
    fn managed(&self) -> bool {
        false
    }
    fn allow_env(&self, _key: &str) -> Result<(), u16> {
        Err(403)
    }
    /// Apply all validated field changes and secrets atomically. Recheck administrator locks.
    fn save(&self, panel: &Panel, changes: Changes) -> Result<(), u16>;
    fn ready(&self, name: &str) -> Result<bool, u16>;
    fn activate(&self, name: &str) -> Result<(), u16>;
    fn invalidate(&self);
    fn manifest(&self, _name: &str) -> bool {
        false
    }
    fn setup(&self, _name: &str) -> Reply {
        Err(403)
    }
}
pub trait ProviderStore {
    fn transaction(&self) -> Result<Box<dyn ProviderTransaction + '_>, u16>;
}
pub struct MemoryProviders<'a> {
    pub profiles: BTreeMap<String, &'a dyn ProviderStore>,
    pub default_profile: &'a str,
    pub writable: bool,
    pub allow_setup: bool,
}
fn save(tx: &dyn ProviderTransaction, panel: &Panel, input: &Value) -> Result<(), u16> {
    let changes = panel.changes(&tx.read(panel)?, input)?;
    for key in changes.env.keys() {
        tx.allow_env(key)?
    }
    tx.save(panel, changes)
}
impl Host for MemoryProviders<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "get_memory_provider_config") => true,
                ("PUT", "update_memory_provider_config") => self.writable,
                ("POST", "setup_memory_provider") => {
                    self.writable
                        && self.allow_setup
                        && call.principal.is_some_and(|p| p.local_owner)
                }
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let name = args["name"]
            .as_str()
            .filter(|s| MEMORY_PROVIDER_NAME_PATTERN.is_match(s))
            .ok_or(404u16)?;
        let owner = settings_owner(&call, self.default_profile)?;
        let tx = self.profiles.get(owner).ok_or(404u16)?.transaction()?;
        let op = call.request.route.operation;
        let declared = args["surface"] == "declared";
        if op != "get_memory_provider_config" && tx.managed() {
            return Err(409);
        }
        let panel = tx.panel(name, declared)?;
        if let Some(panel) = &panel {
            if panel.name != name || declared == (panel.storage == Storage::Native) {
                return Err(503);
            }
        }
        if op == "get_memory_provider_config" {
            return match panel {
                Some(p) if p.storage == Storage::Unsupported => p.payload(&Snapshot::default()),
                Some(p) => p.payload(&tx.read(&p)?),
                None if declared => Ok(json!({"name":name,"label":name,"fields":[],"docs_url":""})),
                None => {
                    Ok(json!({"name":name,"label":name,"fields":[],"setup":tx.setup_info(name)}))
                }
            };
        }
        let values = &call.json.ok_or(422u16)?["values"];
        if op == "setup_memory_provider" {
            if let Some(p) = panel {
                if values.as_object().is_some_and(|o| !o.is_empty()) {
                    save(tx.as_ref(), &p, values)?
                }
            } else if !tx.manifest(name) {
                return Err(404);
            }
            tx.invalidate();
            return tx.setup(name);
        }
        let p = panel.ok_or(404u16)?;
        if p.storage == Storage::Unsupported {
            return Err(400);
        }
        save(tx.as_ref(), &p, values)?;
        tx.invalidate();
        if !declared && !tx.ready(name)? {
            return Err(400);
        }
        tx.activate(name)?;
        if declared {
            Ok(json!({"ok":true}))
        } else {
            Ok(json!({"ok":true,"active":name}))
        }
    }
}
