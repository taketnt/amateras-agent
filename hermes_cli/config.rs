//! Local config commands. Preserve raw references and never expand secrets for display.
use super::{
    config_backend::{
        parse, parse_value, read_config_doc, read_versioned, update_config, ExpectedVersion,
    },
    config_defaults::{default_config, CONFIG_VERSION},
    config_migrations::{plan_migrations, MigrationInputs},
    config_schema::validate_registered_sections,
    config_secret_refs::is_sensitive_key,
    config_set_scalars::{coerce_float, coerce_int, legacy_boolean_word, quoted_bool, scalar_word},
    config_show::show_config,
    config_store::{merge_user_config, ConfigPatch},
    config_value_checks::{looks_structured_value, validate_config_structure},
    subcommands::{_shared::Parsed, config as parser},
};
use serde_json::{json, Value};
use std::path::Path;

/// Traverse literal dictionary keys. Missing paths and explicit null are distinct.
/// Unlike CLI dotted paths, this never joins keys or indexes arrays.
pub fn cfg_get<'a>(cfg: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    cfg.as_object()?;
    keys.iter()
        .try_fold(cfg, |node, key| node.as_object()?.get(*key))
}

// Each view takes its own input object. A provider block or session override
// must not accidentally inherit keys from the root document. Defaults are
// shared immutable values and are only constructed on the first miss.
macro_rules! readers {
    (@path $name:ident) => { &[stringify!($name)] };
    (@path $name:ident [$($key:literal),+]) => { &[$($key),+] };
    (@fallback) => { &serde_json::Value::Null };
    (@fallback $default:tt) => {{
        static DEFAULT: std::sync::LazyLock<serde_json::Value> =
            std::sync::LazyLock::new(|| serde_json::json!($default));
        &*DEFAULT
    }};
    ($($scope:ident { $($name:ident $([$($key:literal),+])? $(=> $default:tt)?,)+ })+) => {
        /// Raw dictionary reads, before caller-specific coercion or validation.
        pub mod config_inputs {
            use $crate::hermes_cli::config::{cfg_get, readers};
            $(
                #[derive(Clone, Copy)]
                pub struct $scope<'a>(pub &'a serde_json::Value);
                impl<'a> $scope<'a> {
                    $(
                        pub fn $name(self) -> &'a serde_json::Value {
                            match cfg_get(self.0, readers!(@path $name $([$($key),+])?)) {
                                Some(value) => value,
                                None => readers!(@fallback $($default)?),
                            }
                        }
                    )+
                }
            )+
        }
    };
}
pub(crate) use readers;

pub fn split_key_path(key: &str) -> Result<Vec<String>, String> {
    if key.len() > 4096 || key.chars().any(char::is_control) {
        return Err("invalid config path".into());
    }
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut chars = key.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&'.') => {
                chars.next();
                part.push('.');
            }
            '.' => parts.push(std::mem::take(&mut part)),
            _ => part.push(ch),
        }
    }
    parts.push(part);
    if parts.len() > 96 || parts.iter().any(|p| p.trim().is_empty() || p.trim() != p) {
        return Err("invalid config path".into());
    }
    Ok(parts)
}

pub(super) fn step(doc: &Value, path: &[String]) -> (String, usize) {
    if let Some(map) = doc.as_object() {
        for n in (2..=path.len()).rev() {
            let name = path[..n].join(".");
            if map.contains_key(&name) {
                return (name, n);
            }
        }
    }
    (path[0].clone(), 1)
}

pub fn lookup<'a>(mut doc: &'a Value, mut path: &[String]) -> Option<&'a Value> {
    while !path.is_empty() {
        let (name, used) = step(doc, path);
        doc = if let Some(items) = doc.as_array() {
            items.get(name.parse::<usize>().ok()?)?
        } else {
            doc.get(&name)?
        };
        path = &path[used..];
    }
    Some(doc)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("EDITOR", InputType::Text, None),
        Input::new("VISUAL", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        custom_providers,
        fallback_model,
        model,
        platform_toolsets,
        terminal,
    }
    UserConfig {
        model,
    }
}

crate::native::failure::named! {
    InvalidUserConfigError: ["RuntimeError", "Exception"],
}

pub fn suffix_platform_secret_env_suffixes(value: &str) -> bool {
    ["_TOKEN", "_SECRET", "_KEY", "_PASSWORD", "_JSON"]
        .iter()
        .any(|part| value.ends_with(part))
}

pub fn suffix_non_secret_key_suffixes(value: &str) -> bool {
    ["_url", "_host", "_user", "_id", "_domain", "_scheme"]
        .iter()
        .any(|part| value.ends_with(part))
}

pub fn matches_secret_config_keys(value: &str) -> bool {
    matches!(
        value,
        "api_key"
            | "apikey"
            | "key"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "secret"
            | "client_secret"
            | "password"
            | "passwd"
            | "authorization"
            | "private_key"
            | "bearer"
            | "jwt"
    )
}

pub fn matches_supported_install_methods(value: &str) -> bool {
    matches!(
        value,
        "apt" | "docker" | "nix" | "nixos" | "home-manager" | "git" | "unknown"
    )
}

pub fn matches_custom_provider_like_fields(value: &str) -> bool {
    matches!(
        value,
        "base_url" | "api_key" | "rate_limit_delay" | "api_mode"
    )
}

pub fn lookup_known_container_types(key: &str) -> Option<&'static str> {
    match key {
        "custom_providers"
        | "plugins.enabled"
        | "plugins.disabled"
        | "model_catalog.excluded_providers" => Some("list"),
        "providers" | "model.aliases" | "model_aliases" => Some("mapping"),
        _ => None,
    }
}

pub fn matches_nix_managed_systems(value: &str) -> bool {
    matches!(value, "nixos" | "home-manager")
}

pub fn matches_env_config_keys(value: &str) -> bool {
    matches!(
        value,
        "OPENROUTER_API_KEY"
            | "OPENAI_API_KEY"
            | "ANTHROPIC_API_KEY"
            | "VOICE_TOOLS_OPENAI_KEY"
            | "EXA_API_KEY"
            | "PARALLEL_API_KEY"
            | "FIRECRAWL_API_KEY"
            | "FIRECRAWL_API_URL"
            | "FIRECRAWL_GATEWAY_URL"
            | "TOOL_GATEWAY_URL"
            | "CONNECTOR_GATEWAY_URL"
            | "TOOL_GATEWAY_DOMAIN"
            | "TOOL_GATEWAY_SCHEME"
            | "TOOL_GATEWAY_USER_TOKEN"
            | "TAVILY_API_KEY"
            | "PERPLEXITY_API_KEY"
            | "API_SERVER_KEY"
            | "BROWSERBASE_API_KEY"
            | "BROWSERBASE_PROJECT_ID"
            | "BROWSER_USE_API_KEY"
            | "FAL_KEY"
            | "TELEGRAM_BOT_TOKEN"
            | "DISCORD_BOT_TOKEN"
            | "TERMINAL_SSH_HOST"
            | "TERMINAL_SSH_USER"
            | "TERMINAL_SSH_KEY"
            | "SUDO_PASSWORD"
            | "SLACK_BOT_TOKEN"
            | "SLACK_APP_TOKEN"
            | "GITHUB_TOKEN"
    )
}

pub fn prefix_env_var_name_deny_prefixes(value: &str) -> bool {
    ["LD_", "DYLD_", "GIT_CONFIG_"]
        .iter()
        .any(|part| value.starts_with(part))
}

pub fn suffix_secret_config_key_suffixes(value: &str) -> bool {
    [
        "_api_key",
        "_token",
        "_secret",
        "_password",
        "_key",
        "_access_key",
    ]
    .iter()
    .any(|part| value.ends_with(part))
}

pub fn matches_unlimited_spellings(value: &str) -> bool {
    matches!(
        value,
        "none" | "null" | "unlimited" | "infinite" | "infinity" | "inf" | "∞" | "-1" | "0"
    )
}

crate::native::patterns::compiled!(ENV_VAR_NAME_PATTERN, r#"^[A-Za-z_][A-Za-z0-9_]*$"#);

crate::native::patterns::compiled!(ENV_PLACEHOLDER_PATTERN, r#"^\$\{[A-Za-z_][A-Za-z0-9_]*\}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        description => "",
        tools => [],
        url,
    }
    Item {
        name,
    }
    Results {
        failed_step,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        kind,
        label,
        name,
        optional_env || [],
        requires_env || [],
    }
    Meta {
        category || "messaging",
        description,
        name,
        prompt,
        url || null,
    }
}

/// A declaration only. Actual environment values are never consulted.
#[derive(Debug, PartialEq, Eq)]
pub struct PlatformEnvEntry<'a> {
    pub name: &'a str,
    pub required: bool,
    pub secret: bool,
    pub category: &'a str,
    pub description: Option<&'a str>,
    pub prompt: Option<&'a str>,
    pub url: Option<&'a str>,
}

pub fn platform_manifest_env_entries(
    manifest: &Value,
    optional: bool,
) -> Vec<PlatformEnvEntry<'_>> {
    let m = runtime_inputs::Manifest(manifest);
    let mut entries = Vec::new();
    for (required, section) in [(true, m.requires_env()), (false, m.optional_env())] {
        if !required && !optional {
            continue;
        }
        for entry in section.as_array().into_iter().flatten() {
            let meta = runtime_inputs::Meta(entry);
            let Some(name) = entry
                .as_str()
                .or_else(|| meta.name().as_str())
                .filter(|s| super::config_env_routing::valid_name(s))
            else {
                continue;
            };
            let secret = crate::native::json_truthy(&entry["password"])
                || crate::native::json_truthy(&entry["secret"])
                || (entry["password"] != false
                    && suffix_platform_secret_env_suffixes(&name.to_ascii_uppercase()));
            entries.push(PlatformEnvEntry {
                name,
                required,
                secret,
                category: meta.category().as_str().unwrap_or("messaging"),
                description: meta.description().as_str().filter(|s| !s.is_empty()),
                prompt: meta.prompt().as_str().filter(|s| !s.is_empty()),
                url: meta.url().as_str().filter(|s| !s.is_empty()),
            })
        }
    }
    entries
}

/// Build the local configuration form from already selected platform manifests.
/// First declaration wins. A later secret declaration still requires masking.
pub fn manifest_env_info(manifests: &[(&str, &Value)]) -> serde_json::Map<String, Value> {
    let mut info = serde_json::Map::new();
    for &(directory, raw) in manifests {
        let m = runtime_inputs::Manifest(raw);
        if raw.get("kind").is_some() && m.kind() != "platform" {
            continue;
        }
        let label = [m.label(), m.name()]
            .into_iter()
            .filter_map(Value::as_str)
            .find(|s| !s.is_empty())
            .unwrap_or(directory);
        for entry in platform_manifest_env_entries(raw, true) {
            let field=info.entry(entry.name.to_ascii_uppercase()).or_insert_with(||json!({
                "description":entry.description.map(str::to_owned).unwrap_or_else(||format!("{label} configuration")),
                "prompt":entry.prompt.unwrap_or(entry.name),"url":entry.url,"password":entry.secret,"category":entry.category
            }));
            if entry.secret {
                field["password"] = true.into();
            }
        }
    }
    info
}

/// Collect only plugin-owned messaging secrets. Core and provider names
/// must retain their existing classification even under case changes.
pub fn manifest_secret_envs(
    manifests: &[(&str, &Value)],
    core: impl IntoIterator<Item = impl AsRef<str>>,
) -> std::collections::BTreeSet<String> {
    let reserved: std::collections::BTreeSet<_> = core
        .into_iter()
        .map(|k| k.as_ref().to_ascii_uppercase())
        .collect();
    manifests
        .iter()
        .filter(|(_, m)| m.get("kind").is_none_or(|k| k == "platform"))
        .flat_map(|(_, m)| platform_manifest_env_entries(m, true))
        .filter(|e| e.secret && e.category == "messaging")
        .map(|e| e.name.to_ascii_uppercase())
        .filter(|name| !reserved.contains(name))
        .collect()
}

crate::native::inputs::required! {
    Config {
        max_turns,
    }
    Field {
        key,
    }
    Info {
        url,
    }
    Item {
        name,
    }
    Results {
        config_added,
        env_added,
        warnings,
    }
    Var {
        description,
        key,
        name,
        prompt,
        url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    AgentConfig {
        max_turns ["max_turns"],
    }
    Config {
        agent ["agent"],
        fallback_model ["fallback_model"],
        max_turns ["max_turns"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Manifest {
        label_or_name ["label", "name"],
    }
    RawDefault {
        model_or_default ["model", "default"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        custom_providers,
        fallback_model,
        model,
        platform_toolsets,
        terminal,
    }
    Expanded {
        security || {},
    }
    Hit {
        security || {},
    }
    Loaded {
        terminal,
    }
    Normalized {
        fallback_model => {},
        security || {},
    }
    RawDefault {
        default_field ["default"],
        model,
        provider || "",
    }
    UserConfig {
        model,
    }
    Var {
        url,
    }
}

crate::native::inputs::edits! {
    Config {
        pop_max_turns remove ["max_turns"] => null,
    }
    ModelCfg {
        pop_api remove ["api"] => null,
        pop_api_mode remove ["api_mode"] => null,
        pop_base_url remove ["base_url"] => null,
        pop_key_env remove ["key_env"] => null,
    }
}

crate::native::inputs::assign! {
    AgentConfig {
        set_max_turns ["max_turns"],
    }
    Config {
        set_agent ["agent"],
    }
    RawGood {
        set_agent ["agent"],
    }
    UserConfig {
        set_model ["model"],
    }
}

crate::native::inputs::checks! {
    Info {
        has_url ["url"] truthy,
    }
    Manifest {
        kind_is_not_platform ["kind"] ne => "platform",
    }
    Results {
        failed_step_is_not_null ["failed_step"] ne => null,
    }
    Var {
        has_url ["url"] truthy,
    }
}

crate::native::inputs::normalized! {
    RawDefault {
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
fn edit(doc: &mut Value, path: &[String], value: Option<Value>) -> Result<(), String> {
    let mut patch = ConfigPatch::default();
    let key = path.join(".");
    if let Some(v) = value {
        patch.set.insert(key, v);
    } else {
        patch.unset.push(key)
    }
    *doc = patch.apply(doc, &[])?;
    Ok(())
}

pub fn coerce_config_set_value(key: &str, value: &str, default: &Value) -> Result<Value, String> {
    if default.is_string() && !(key == "model" && looks_structured_value(value)) {
        return Ok(legacy_boolean_word(key, value)
            .map(Value::Bool)
            .unwrap_or_else(|| json!(value)));
    }
    if let Some(word) = scalar_word(value) {
        return Ok(word);
    }
    if default.is_boolean() {
        if let Some(b) = quoted_bool(value.trim()) {
            return Ok(json!(b));
        }
    }
    if let Some(n) = coerce_int(value) {
        return Ok(Value::Number(n));
    }
    if let Some(n) = coerce_float(value) {
        return Ok(json!(n));
    }
    if looks_structured_value(value) {
        let container = parse_value(value)?;
        if !container.is_object() && !container.is_array() {
            return Err("expected YAML mapping or list".into());
        }
        return Ok(container);
    }
    Ok(json!(value))
}

pub fn is_env_config_key(key: &str) -> bool {
    if key.contains('.') {
        return false;
    }
    let name = key.to_ascii_uppercase();
    matches_env_config_keys(&name)
        || name.starts_with("TERMINAL_SSH")
        || ["_API_KEY", "_TOKEN", "_SECRET"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}
pub fn is_secret_config_key(key: &str) -> bool {
    let leaf = key
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .replace('-', "_");
    if is_env_config_key(key) {
        !suffix_non_secret_key_suffixes(&leaf)
    } else {
        matches_secret_config_keys(&leaf) || suffix_secret_config_key_suffixes(&leaf)
    }
}
pub const TURN_LIMIT_UNLIMITED: usize = isize::MAX as usize;
/// On save, an explicit nested null takes precedence over a legacy root key.
pub fn normalize_max_turns_config(mut config: Value) -> Value {
    let root = required_inputs::Config(&config).max_turns().ok();
    if root.is_some() || config.is_object() && membership::Config(&config).agent() == Some(true) {
        let mut agent = super::config_read_errors::section_mapping(&config, "agent");
        if let Some(turns) =
            root.filter(|_| membership::AgentConfig(&agent).max_turns() == Some(false))
        {
            agent["max_turns"] = turns.clone();
        }
        if let Some(map) = config.as_object_mut() {
            map.remove("max_turns");
            map.insert("agent".into(), agent);
        }
    }
    config
}

/// Extract the model name and optional provider from either profile format.
pub fn split_model_config_default(raw: &Value) -> (String, String) {
    fn name(v: &Value) -> String {
        if !crate::native::json_truthy(v) {
            return String::new();
        }
        match v {
            Value::String(s) => s.trim().to_owned(),
            Value::Bool(true) => "True".into(),
            _ => v.to_string(),
        }
    }
    if raw.is_object() {
        (
            name(alternatives::RawDefault(raw).model_or_default()),
            name(&raw["provider"]),
        )
    } else {
        (name(raw), String::new())
    }
}

pub fn canonicalize_config(config: Value) -> Value {
    super::config_model_section::normalize_root_model_keys(&normalize_max_turns_config(config))
}

fn named_items(items: &Value) -> Option<std::collections::BTreeMap<&str, &Value>> {
    let mut names = std::collections::BTreeMap::new();
    for item in items.as_array()? {
        let name = required_inputs::Item(item).name().ok()?.as_str()?;
        if names.insert(name, item).is_some() {
            return None;
        }
    }
    Some(names)
}

/// Restore unchanged references before persisting an expanded profile. Match
/// named entries across reorders only when both lists have unique names.
pub fn preserve_env_ref_templates(
    current: &mut Value,
    raw: &Value,
    loaded: &Value,
    env: &super::config_env_refs::EnvRefs<'_>,
) {
    if current.is_string()
        && raw
            .as_str()
            .is_some_and(|s| s.contains("${") && s.contains('}'))
    {
        if current == loaded
            || current == raw
            || &super::config_env_refs::expand_env_vars(raw, env) == current
        {
            *current = raw.clone();
        }
        return;
    }
    if current.is_array() && raw.is_array() {
        let indexed = named_items(current).and_then(|_| named_items(raw));
        let prior = named_items(loaded);
        if let Value::Array(items) = current {
            for (idx, item) in items.iter_mut().enumerate() {
                let (original, expanded) = if let Some(names) = &indexed {
                    let name = item["name"].as_str().unwrap_or_default();
                    (
                        names.get(name).copied().unwrap_or(&Value::Null),
                        prior
                            .as_ref()
                            .and_then(|m| m.get(name))
                            .copied()
                            .unwrap_or(&Value::Null),
                    )
                } else {
                    (&raw[idx], &loaded[idx])
                };
                preserve_env_ref_templates(item, original, expanded, env);
            }
        }
        return;
    }
    if let Value::Object(map) = current {
        for (key, value) in map {
            preserve_env_ref_templates(value, &raw[key], &loaded[key], env);
        }
    }
}

pub type ConfigPaths = std::collections::BTreeSet<Vec<String>>;

/// Paths are segments, so a literal dot in a key cannot preserve a sibling.
pub fn explicit_config_paths(raw: &Value, defaults: &Value) -> ConfigPaths {
    fn collect(v: &Value, default: &Value, path: &mut Vec<String>, paths: &mut ConfigPaths) {
        if let Some(map) = v.as_object() {
            for (key, child) in map {
                path.push(key.clone());
                collect(child, &default[key], path, paths);
                path.pop();
            }
        } else if !path.is_empty() && !default.is_object() {
            paths.insert(path.clone());
        }
    }
    let mut paths = ConfigPaths::new();
    collect(raw, defaults, &mut Vec::new(), &mut paths);
    paths
}

pub fn strip_default_values(config: &Value, defaults: &Value, preserve: &ConfigPaths) -> Value {
    fn strip(
        v: &Value,
        default: &Value,
        path: &mut Vec<String>,
        keep: &ConfigPaths,
    ) -> Option<Value> {
        if keep.contains(path) || (path.len() == 1 && path[0] == "_config_version") {
            return Some(v.clone());
        }
        if let Some(map) = v.as_object().filter(|m| !m.is_empty()) {
            let mut out = serde_json::Map::new();
            for (key, child) in map {
                path.push(key.clone());
                if let Some(value) = strip(child, &default[key], path, keep) {
                    out.insert(key.clone(), value);
                }
                path.pop();
            }
            return (!out.is_empty()).then_some(Value::Object(out));
        }
        (v != default).then(|| v.clone())
    }
    strip(config, defaults, &mut Vec::new(), preserve).unwrap_or_else(|| json!({}))
}

/// Prepare a sparse profile without writing it. Only paths present before
/// normalization count as authored values. Callers may pin additional paths.
pub fn prepare_sparse_config(
    current: Value,
    raw: &Value,
    loaded: &Value,
    defaults: &Value,
    additional: &ConfigPaths,
    env: &super::config_env_refs::EnvRefs<'_>,
) -> Value {
    let mut normalized = canonicalize_config(current);
    let original = canonicalize_config(raw.clone());
    preserve_env_ref_templates(&mut normalized, &original, loaded, env);
    let mut keep = explicit_config_paths(raw, defaults);
    keep.extend(additional.iter().cloned());
    strip_default_values(&normalized, defaults, &keep)
}

pub fn resolve_turn_limit(raw: &Value, default: usize) -> usize {
    let n = match raw {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.trim().to_ascii_lowercase();
            if matches_unlimited_spellings(&s) {
                return TURN_LIMIT_UNLIMITED;
            }
            if let Ok(n) = s.parse::<usize>() {
                return if n == 0 { TURN_LIMIT_UNLIMITED } else { n };
            }
            s.parse::<f64>().ok()
        }
        _ => None,
    };
    match n.filter(|v| v.is_finite()) {
        Some(v) if v < 1. => TURN_LIMIT_UNLIMITED,
        Some(v) => v as usize,
        None => default,
    }
}
fn sensitive(key: &str) -> bool {
    key.replace("\\.", ".").split('.').any(|name| {
        is_sensitive_key(name)
            || is_secret_config_key(name)
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "headers"
                    | "extra_headers"
                    | "http_headers"
                    | "env"
                    | "docker_env"
                    | "credentials"
                    | "auth"
                    | "secrets"
                    | "cookies"
                    | "proxy"
            )
    })
}

fn envelope(node: &Value) -> bool {
    node.as_object().is_some_and(|m| {
        m.len() == 2 && m.contains_key("encoding") && m.get("value").is_some_and(Value::is_string)
    })
}

/// A YAML alias can expose the same scalar outside its original secret field.
/// Resolve display paths after masking the complete document.
pub(super) fn safe_display(doc: &Value) -> Value {
    use std::collections::BTreeSet;
    fn collect<'a>(v: &'a Value, hidden: bool, values: &mut BTreeSet<&'a str>) {
        match v {
            Value::Object(fields) => {
                for (k, item) in fields {
                    collect(
                        item,
                        hidden || sensitive(k) || k == "value" && envelope(v),
                        values,
                    )
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect(item, hidden, values)
                }
            }
            Value::String(text) if hidden && !text.is_empty() => {
                values.insert(text);
            }
            _ => (),
        }
    }
    fn mask(v: &Value, values: &BTreeSet<&str>) -> Value {
        match v {
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(key, item)| {
                        let value = if sensitive(key) || key == "value" && envelope(v) {
                            json!("***")
                        } else {
                            mask(item, values)
                        };
                        (key.clone(), value)
                    })
                    .collect(),
            ),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| mask(item, values)).collect())
            }
            Value::String(text) if values.contains(text.as_str()) => json!("***"),
            _ => v.clone(),
        }
    }
    let mut values = BTreeSet::new();
    collect(doc, false, &mut values);
    mask(doc, &values)
}

fn protected(value: &Value) -> bool {
    if envelope(value) {
        return true;
    }
    match value {
        Value::Object(m) => m
            .iter()
            .any(|(k, v)| sensitive(k) || k.starts_with('_') || protected(v)),
        Value::Array(items) => items.iter().any(protected),
        _ => false,
    }
}

fn schema_key(defaults: &Value, parts: &[String]) -> bool {
    let path = parts.iter().map(String::as_str).collect::<Vec<_>>();
    if matches!(
        path.as_slice(),
        ["skills", "disabled" | "platform_disabled", ..] | ["agent", "disabled_toolsets", ..]
    ) {
        return true;
    }
    if matches!(
        path[0],
        "custom_providers"
            | "fallback_model"
            | "model"
            | "model_aliases"
            | "platforms"
            | "mcp_servers"
            | "providers"
    ) || super::config_runtime_keys::is_runtime_read_key(
        &path,
        &Default::default(),
        |_| false,
        Default::default,
    ) {
        return true;
    }
    let mut node = defaults;
    for part in parts {
        if node.as_object().is_some_and(|m| m.is_empty()) || node.is_array() {
            return true;
        }
        let Some(child) = node.get(part) else {
            return false;
        };
        node = child;
    }
    true
}

fn suggestion(defaults: &Value, parts: &[String]) -> Option<String> {
    for i in 1..parts.len() {
        if lookup(defaults, &parts[i..]).is_some() {
            return Some(parts[i..].join("."));
        }
    }
    for (i, part) in parts.iter().enumerate() {
        let fields = lookup(defaults, &parts[..i])?.as_object()?;
        if fields.contains_key(part) {
            continue;
        }
        if part.len() > 128 {
            return None;
        }
        let distance = |s: &str| {
            let mut row = (0..=part.len()).collect::<Vec<usize>>();
            for (a, x) in s.bytes().enumerate() {
                let mut prev = row[0];
                row[0] = a + 1;
                for (b, y) in part.bytes().enumerate() {
                    let n = (prev + usize::from(x != y)).min(row[b].min(row[b + 1]) + 1);
                    prev = std::mem::replace(&mut row[b + 1], n);
                }
            }
            row[part.len()]
        };
        let (d, k) = fields.keys().map(|k| (distance(k), k)).min()?;
        if d > 2 || d * 2 > part.len() {
            return None;
        }
        let mut corrected = parts.to_vec();
        corrected[i] = k.clone();
        return Some(corrected.join("."));
    }
    None
}

fn compatible(key: &str, v: &Value, default: &Value) -> bool {
    if key == "model" {
        return v.is_string() || v.is_object();
    }
    if key == "fallback_model" {
        return v.is_array() || v.is_object();
    }
    if matches!(
        key,
        "custom_providers" | "skills.disabled" | "agent.disabled_toolsets"
    ) {
        return v.is_array();
    }
    if matches!(key, "model.provider" | "model.base_url" | "model.default") {
        return v.is_string();
    }
    match default {
        Value::Null => true,
        Value::Bool(_) => v.is_boolean(),
        Value::Number(n) if n.is_f64() => v.is_number(),
        Value::Number(_) => v.is_i64() || v.is_u64(),
        Value::String(_) => v.is_string(),
        Value::Array(_) => v.is_array(),
        Value::Object(_) => v.is_object(),
    }
}

fn validate_shape(key: &str, value: &Value, default: &Value) -> Result<(), String> {
    if !compatible(key, value, default) {
        return Err("incompatible configuration type".into());
    }
    if let Some(fields) = value.as_object() {
        for (name, child) in fields {
            let nested = format!("{key}.{name}");
            if let Some(slot) = default.get(name) {
                validate_shape(&nested, child, slot)?;
            } else if key == "model" && !compatible(&nested, child, &Value::Null) {
                return Err("incompatible model field".into());
            }
        }
    }
    Ok(())
}

fn check_changes(old: &Value, new: &Value, defaults: &Value) -> Result<(), String> {
    let previous = validate_registered_sections(old);
    if validate_registered_sections(new)
        .iter()
        .any(|i| !previous.contains(i))
    {
        return Err("invalid registered configuration section".into());
    }
    let before = validate_config_structure(old, defaults);
    if let Some(issue) = validate_config_structure(new, defaults)
        .iter()
        .find(|i| i.severity == "error" && !before.contains(i))
    {
        return Err(issue.message.clone());
    }
    Ok(())
}

fn prepare_patch(
    doc: &Value,
    requested: ConfigPatch,
    defaults: &Value,
    force: bool,
) -> Result<Value, String> {
    let mut patch = ConfigPatch::default();
    for (key, v) in requested.set {
        let parts = split_key_path(&key)?;
        if sensitive(&key) || parts.iter().any(|p| p.starts_with('_')) || protected(&v) {
            return Err("protected configuration field".into());
        }
        if !force && !schema_key(defaults, &parts) {
            return Err(super::config_key_notices::unknown_subkey_refusal(
                &key,
                suggestion(defaults, &parts).as_deref(),
                |s, _| s.to_owned(),
            ));
        }
        let target = super::config_section_guard::guard_section_overwrite(&key, &v, doc, force)
            .map_err(|_| "cannot replace a section without --force")?;
        let dest = split_key_path(&target)?;
        let current = lookup(doc, &dest);
        if current.is_some_and(protected) {
            return Err("cannot replace a protected section".into());
        }
        if !force && current.is_some_and(Value::is_object) {
            return Err("cannot replace a mapping without --force".into());
        }
        let default = lookup(defaults, &dest).or(current).unwrap_or(&Value::Null);
        validate_shape(&target, &v, default)?;
        if patch.set.insert(target, v).is_some() {
            return Err("duplicate configuration target".into());
        }
    }
    for key in requested.unset {
        let parts = split_key_path(&key)?;
        if sensitive(&key)
            || parts.iter().any(|p| p.starts_with('_'))
            || lookup(doc, &parts).is_some_and(protected)
        {
            return Err("protected configuration field".into());
        }
        patch.unset.push(key)
    }
    for key in patch.set.keys().chain(&patch.unset) {
        let parts = split_key_path(key)?;
        if (0..parts.len()).any(|i| lookup(doc, &parts[..i]).is_some_and(envelope)) {
            return Err("protected credential envelope".into());
        }
    }
    let next = if doc["model"].is_string()
        && patch
            .set
            .keys()
            .any(|k| k.starts_with("model.") && !doc.as_object().is_some_and(|o| o.contains_key(k)))
    {
        let mut promoted = doc.clone();
        promoted["model"] = json!({"default":doc["model"]});
        patch.apply(&promoted, &[])?
    } else {
        patch.apply(doc, &[])?
    };
    check_changes(doc, &next, defaults)?;
    reject_carried_credentials(doc, &next)?;
    Ok(next)
}

/// Refuse to send existing credentials to a newly selected endpoint.
fn reject_carried_credentials(old: &Value, new: &Value) -> Result<(), String> {
    if let Some(fields) = old.as_object() {
        if protected(old)
            && ["provider", "base_url", "api_base", "endpoint"]
                .iter()
                .any(|k| old[k] != new[k])
        {
            return Err("change credentials and endpoint through dedicated setup".into());
        }
        for (k, v) in fields {
            if let Some(child) = new.get(k) {
                reject_carried_credentials(v, child)?
            }
        }
    } else if let Some(items) = old.as_array() {
        for (i, v) in items.iter().enumerate() {
            if let Some(child) = new.get(i) {
                reject_carried_credentials(v, child)?
            }
        }
    }
    Ok(())
}

fn parse_patch(text: &str) -> Result<ConfigPatch, String> {
    let value = parse(text)?;
    if value
        .as_object()
        .unwrap()
        .keys()
        .any(|k| !matches!(k.as_str(), "set" | "unset"))
    {
        return Err("expected only set and unset in patch".into());
    }
    let mut patch = ConfigPatch::default();
    if let Some(sets) = value.get("set") {
        patch.set = sets
            .as_object()
            .ok_or("set must be a mapping")?
            .clone()
            .into_iter()
            .collect();
    }
    if let Some(unset) = value.get("unset") {
        for key in unset.as_array().ok_or("unset must be a list")? {
            patch
                .unset
                .push(key.as_str().ok_or("invalid unset path")?.to_owned())
        }
    }
    if patch.set.is_empty() && patch.unset.is_empty() {
        return Err("empty configuration patch".into());
    }
    for key in patch.set.keys().chain(&patch.unset) {
        if crate::approval::detection::config_set::policy_key(&key.replace("\\.", ".")) {
            return Err("use config set or unset for approval policy".into());
        }
    }
    Ok(patch)
}

fn save(home: &Path, version: ExpectedVersion, next: Value) -> Result<String, String> {
    let receipt = update_config(home, version, |doc| {
        *doc = next;
        Ok(())
    })?;
    Ok(if !receipt.changed {
        "No changes"
    } else if receipt.normalized {
        "Updated config.yaml (reformatted YAML, original in backups/config)"
    } else {
        "Updated config.yaml"
    }
    .into())
}

pub fn config_command(home: &Path, words: &[&str]) -> Result<String, String> {
    let args = match parser::parse(words)? {
        Parsed::Help(help) => return Ok(help),
        Parsed::Args(args) => args,
    };
    let cmd = args["config_command"].as_str().unwrap_or("show");
    if cmd == "check" {
        if args["environment"] == true {
            return super::env_loader::environment_report(home, args["module"].as_str());
        }
        if args["module"].is_string() {
            return Err("--module requires --environment".into());
        }
    }
    match cmd {
        "path" => return Ok(home.join("config.yaml").display().to_string()),
        "env-path" => return Ok(home.join(".env").display().to_string()),
        "edit" => return Err("interactive configuration is unavailable".into()),
        _ => {}
    }
    let defaults = default_config();
    if cmd == "show" {
        return Ok(show_config(&merge_user_config(
            &defaults,
            read_config_doc(home)?,
        )));
    }
    if cmd == "get" {
        let key = args["key"].as_str().ok_or("config key required")?;
        let parts = split_key_path(key)?;
        let raw = read_config_doc(home)?;
        let doc = if args["raw"] == true {
            raw
        } else {
            merge_user_config(&defaults, raw)
        };
        lookup(&doc, &parts).ok_or("config key not found")?;
        let shown = lookup(&safe_display(&doc), &parts)
            .cloned()
            .unwrap_or_else(|| json!("***"));
        if args["json"] != true {
            if let Some(s) = shown.as_str() {
                return Ok(s.to_owned());
            }
        }
        return Ok(shown.to_string());
    }
    let (source, version) = if cmd == "check" && super::config_backend::user_config_ignored() {
        return Ok("User configuration ignored".into());
    } else {
        read_versioned(home)?
    };
    let doc = parse(&source)?;
    if matches!(cmd, "check" | "migrate") {
        let inputs = MigrationInputs {
            raw_config_text: source,
            ..Default::default()
        };
        let plan = plan_migrations(&doc, CONFIG_VERSION, &inputs)?;
        let mut report = format!(
            "migration steps: {:?}, review: {:?}, write required: {}",
            plan.changes, plan.review, plan.needs_write
        );
        if cmd == "check" {
            let issues = validate_config_structure(&doc, &defaults);
            report.push_str(&format!("\nconfiguration issues: {}", issues.len()));
            for issue in issues.iter().take(50) {
                report.push_str(&format!(
                    "\n{}: {}. {}",
                    issue.severity, issue.message, issue.hint
                ))
            }
            return Ok(report);
        }
        if args["apply"] != true {
            return Ok(report);
        }
        if version == ExpectedVersion::Missing {
            return Err("no config.yaml to migrate".into());
        }
        let stamp = plan.stamp_to.ok_or("manual migration review required")?;
        let mut next = plan.document;
        next["_config_version"] = json!(stamp);
        check_changes(&doc, &next, &defaults)?;
        reject_carried_credentials(&doc, &next)?;
        return save(home, version, next);
    }
    let patch = if cmd == "patch" {
        parse_patch(args["patch"].as_str().ok_or("patch required")?)?
    } else {
        let key = args["key"].as_str().ok_or("config key required")?;
        let parts = split_key_path(key)?;
        let mut patch = ConfigPatch::default();
        match cmd {
            "set" => {
                let value = args["value"].as_str().ok_or("config value required")?;
                let default = if key == "model" {
                    &defaults["model"]
                } else {
                    lookup(&defaults, &parts)
                        .or_else(|| lookup(&doc, &parts))
                        .unwrap_or(&Value::Null)
                };
                let v = if matches!(key, "model.provider" | "model.base_url" | "model.default") {
                    json!(value)
                } else {
                    coerce_config_set_value(key, value, default)?
                };
                patch.set.insert(key.into(), v);
            }
            "unset" => patch.unset.push(key.into()),
            _ => return Err("unsupported configuration operation".into()),
        }
        patch
    };
    let next = prepare_patch(&doc, patch, &defaults, args["force"] == true)?;
    if cmd == "patch" && args["apply"] != true {
        return Ok(format!("patch valid, write required: {}", next != doc));
    }
    save(home, version, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_dots_and_indexes_preserve_siblings() {
        let mut v = json!({"models":{"a.1":[{"b":2}], "a.2":3}});
        let key = split_key_path("models.a.1.0.b").unwrap();
        edit(&mut v, &key, Some(json!(4))).unwrap();
        assert_eq!(
            lookup(&v, &split_key_path(r"models.a\.1.0.b").unwrap()),
            Some(&json!(4))
        );
        assert!(edit(
            &mut v,
            &split_key_path("models.a.9.x").unwrap(),
            Some(json!(0))
        )
        .is_err());
        assert_eq!(v["models"]["a.2"], 3);
    }

    #[test]
    fn unset_prunes_only_empty_parents() {
        let mut v = json!({"a":{"b":3}, "c":false});
        edit(&mut v, &split_key_path("a.b").unwrap(), None).unwrap();
        assert_eq!(v, json!({"c":false}));
    }

    #[test]
    fn scalar_coercion_and_masking() {
        assert_eq!(
            coerce_config_set_value("x", "yes", &json!("")).unwrap(),
            "yes"
        );
        assert_eq!(
            coerce_config_set_value("x", "yes", &json!(false)).unwrap(),
            true
        );
        assert_eq!(
            safe_display(&json!([{"api_key":"value"}])),
            json!([{"api_key":"***"}])
        );
    }
}
