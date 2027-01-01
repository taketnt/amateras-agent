//! Data-only memory provider schemas. UI discovery never loads the provider.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const KIND_TEXT: &str = "text";
pub const KIND_SELECT: &str = "select";
pub const KIND_SECRET: &str = "secret";
pub const KIND_BOOL: &str = "bool";
pub const KIND_NUMBER: &str = "number";
pub const KIND_JSON: &str = "json";
pub const STORAGE_FLAT_JSON: &str = "flat_json";
pub const STORAGE_PROVIDER: &str = "provider";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderFieldOption {
    pub value: String,
    pub label: String,
    pub description: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderField {
    pub key: String,
    pub label: String,
    pub kind: String,
    pub default: String,
    pub description: String,
    pub placeholder: String,
    pub options: Vec<ProviderFieldOption>,
    pub env_key: Option<String>,
    pub aliases: Vec<String>,
    pub env_fallbacks: Vec<String>,
    pub inline: bool,
    pub group: String,
    pub info: String,
    pub scope: String,
}
impl ProviderField {
    pub fn is_secret(&self) -> bool {
        self.kind == KIND_SECRET
    }
    pub fn allowed_values(&self) -> BTreeSet<&str> {
        self.options.iter().map(|o| o.value.as_str()).collect()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderConfigSchema {
    pub name: String,
    pub label: String,
    pub storage: String,
    pub docs_url: String,
    pub fields: Vec<ProviderField>,
}
impl ProviderConfigSchema {
    pub fn inline_fields(&self) -> impl Iterator<Item = &ProviderField> {
        self.fields.iter().filter(|f| f.inline)
    }
    /// Secret state comes from a separate presence check. Never project stored
    /// values from the environment or a secret field back to the UI.
    pub fn display_fields(
        &self,
        settings: &Value,
        is_set: impl Fn(&ProviderField) -> bool,
    ) -> Value {
        let mut result = json!({});
        for f in &self.fields {
            result[&f.key] = if f.is_secret() {
                json!({"is_set":is_set(f)})
            } else {
                settings
                    .get(&f.key)
                    .or_else(|| f.aliases.iter().find_map(|k| settings.get(k)))
                    .cloned()
                    .unwrap_or_else(|| Value::String(f.default.clone()))
            };
        }
        result
    }
}
type Parsed<T> = Result<T, &'static str>;
fn read(v: &Value, key: &str, default: &str) -> Parsed<String> {
    match v.get(key) {
        Some(item) => item.as_str().map(str::to_owned).ok_or("expected string"),
        None => Ok(default.into()),
    }
}
fn required(v: &Value, key: &str) -> Parsed<String> {
    v[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or("missing schema field")
}
fn items(v: &Value) -> Parsed<&[Value]> {
    if v.is_null() {
        Ok(&[])
    } else {
        v.as_array().map(Vec::as_slice).ok_or("expected list")
    }
}
fn strings(v: &Value) -> Parsed<Vec<String>> {
    items(v)?
        .iter()
        .map(|s| {
            s.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or("invalid string list")
        })
        .collect()
}
pub fn schema_from_record(record: &Value) -> Parsed<ProviderConfigSchema> {
    let storage = read(record, "storage", STORAGE_FLAT_JSON)?;
    if !matches!(storage.as_str(), STORAGE_FLAT_JSON | STORAGE_PROVIDER) {
        return Err("unsupported storage");
    }
    let mut fields = vec![];
    let mut claimed = BTreeSet::new();
    for raw in items(&record["fields"])? {
        let key = required(raw, "key")?;
        let kind = read(raw, "kind", KIND_TEXT)?;
        if !matches!(
            kind.as_str(),
            KIND_TEXT | KIND_SELECT | KIND_SECRET | KIND_BOOL | KIND_NUMBER | KIND_JSON
        ) {
            return Err("unsupported field kind");
        }
        let aliases = strings(&raw["aliases"])?;
        for k in std::iter::once(&key).chain(&aliases) {
            if !claimed.insert(k.clone()) {
                return Err("ambiguous field alias");
            }
        }
        let mut options = Vec::new();
        for item in items(&raw["options"])? {
            options.push(ProviderFieldOption {
                value: item["value"].as_str().ok_or("missing option")?.into(),
                label: required(item, "label")?,
                description: read(item, "description", "")?,
            })
        }
        let default = read(raw, "default", "")?;
        if kind == KIND_SECRET && (!default.is_empty() || !options.is_empty()) {
            return Err("secret values must not be embedded");
        }
        let field = ProviderField {
            key,
            label: required(raw, "label")?,
            kind,
            default,
            options,
            aliases,
            description: read(raw, "description", "")?,
            placeholder: read(raw, "placeholder", "")?,
            env_key: if raw["env_key"].is_null() {
                None
            } else {
                Some(required(raw, "env_key")?)
            },
            env_fallbacks: strings(&raw["env_fallbacks"])?,
            inline: raw
                .get("inline")
                .map_or(Some(false), Value::as_bool)
                .ok_or("invalid inline flag")?,
            group: read(raw, "group", "")?,
            info: read(raw, "info", "")?,
            scope: read(raw, "scope", "host")?,
        };
        if field.allowed_values().len() != field.options.len() {
            return Err("duplicate option");
        }
        fields.push(field)
    }
    Ok(ProviderConfigSchema {
        name: required(record, "name")?,
        label: required(record, "label")?,
        storage,
        docs_url: read(record, "docs_url", "")?,
        fields,
    })
}
#[derive(Default)]
pub struct SchemaCache(BTreeMap<String, ProviderConfigSchema>);
impl SchemaCache {
    pub fn get_provider_config_schema(
        &mut self,
        name: &str,
        host: impl FnOnce(&str) -> Option<Value>,
    ) -> Option<&ProviderConfigSchema> {
        if !self.0.contains_key(name) {
            let schema = schema_from_record(&host(name)?).ok()?;
            if schema.name != name {
                return None;
            }
            self.0.insert(name.into(), schema);
        }
        self.0.get(name)
    }
    pub fn invalidate(&mut self, name: &str) {
        self.0.remove(name);
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    ProviderFieldOption {
        value,
        label,
        description => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        fields,
    }
}
