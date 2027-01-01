//! Local manifest and static registration validation. Validation is not installation permission.
use super::{
    plugin_sdk::manifest::{capability_lists, drift},
    plugin_validate_core_override::{core_override_findings, Site},
    plugin_validate_locales,
    plugin_validate_private_imports::{Api, ImportSite},
    plugins_install_scan::{scan_plugin, File, LocalReview, ScanResult, Verdict},
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Default, Debug)]
pub struct ValidationReport {
    pub checks: Vec<(String, bool, String)>,
    pub warnings: Vec<String>,
    pub isolation: Option<Value>,
}

impl ValidationReport {
    pub fn add(&mut self, name: &str, ok: bool, detail: &str) {
        self.checks.push((name.into(), ok, detail.into()));
    }
    pub fn failures(&self) -> Vec<&str> {
        self.checks
            .iter()
            .filter(|(_, ok, _)| !ok)
            .map(|(k, _, s)| if s.is_empty() { k.as_str() } else { s.as_str() })
            .collect()
    }
    pub fn ok(&self) -> bool {
        self.checks.iter().all(|(_, ok, _)| *ok)
    }
    pub fn exit_code(&self) -> i32 {
        if self.ok() {
            0
        } else {
            1
        }
    }
    pub fn to_dict(&self) -> Value {
        let checks: Vec<_> = self
            .checks
            .iter()
            .map(|(name, ok, detail)| json!({"name":name,"ok":ok,"detail":detail}))
            .collect();
        json!({"ok":self.ok(),"checks":checks,"warnings":self.warnings,"isolation":self.isolation})
    }
}

pub fn requires_spec_valid(spec: &str) -> bool {
    spec.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .all(|s| {
            let target = [">=", "<=", "==", "!=", ">", "<", "="]
                .into_iter()
                .find_map(|p| s.strip_prefix(p))
                .unwrap_or(s)
                .trim();
            let mut pieces = target.trim_start_matches('v').split('.');
            pieces.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
}

fn env_name(v: &Value) -> bool {
    let Some(name) = v.as_str().or_else(|| v["name"].as_str()) else {
        return false;
    };
    name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

pub fn check_manifest(manifest: &Value) -> ValidationReport {
    let mut r = ValidationReport::default();
    let mut missing = vec![];
    for field in ["name", "version", "description"] {
        if manifest[field].as_str().is_none_or(|s| s.trim().is_empty()) {
            missing.push(field);
        }
    }
    r.add("manifest fields", missing.is_empty(), &missing.join(", "));
    for name in ["requires_amateras", "requires_hermes"] {
        if let Some(v) = manifest.get(name) {
            r.add(name, v.as_str().is_some_and(requires_spec_valid), "");
        }
    }
    let schema = &manifest["config_schema"];
    let valid = schema.is_null()
        || schema.as_array().is_some_and(Vec::is_empty)
        || schema.as_object().is_some_and(|m| {
            m.values().all(|spec| {
                spec.is_object()
                    && (spec["required"].is_null() || spec["required"].is_boolean())
                    && (spec["type"].is_null()
                        || spec["type"].as_str().is_some_and(|t| {
                            matches!(
                                t.to_ascii_lowercase().as_str(),
                                "str"
                                    | "string"
                                    | "secret"
                                    | "int"
                                    | "integer"
                                    | "float"
                                    | "number"
                                    | "bool"
                                    | "boolean"
                                    | "list"
                                    | "array"
                                    | "dict"
                                    | "object"
                            )
                        }))
            })
        });
    r.add("config schema", valid, "");
    let env = &manifest["requires_env"];
    r.add(
        "requires_env",
        env.is_null()
            || env
                .as_array()
                .is_some_and(|items| items.iter().all(env_name)),
        "",
    );
    r
}

fn names(v: &Value) -> Option<BTreeSet<String>> {
    if v.is_null() {
        return Some(BTreeSet::new());
    }
    v.as_array()?
        .iter()
        .map(|n| n.as_str().filter(|s| !s.is_empty()).map(String::from))
        .collect()
}

fn check_capabilities(
    r: &mut ValidationReport,
    m: &Value,
    recorded: &Value,
    builtins: &BTreeSet<String>,
    require_sdk: bool,
) {
    for kind in ["tools", "hooks", "middleware"] {
        let field = format!("provides_{kind}");
        let (Some(declared), Some(actual)) = (names(&m[&field]), names(&recorded[kind])) else {
            r.add(&field, false, "invalid capability list");
            continue;
        };
        r.add(&field, actual.is_subset(&declared), "");
        let memory = names(&recorded[format!("memory_{kind}")]).unwrap_or_default();
        if declared.difference(&actual).any(|s| !memory.contains(s)) {
            r.warnings
                .push(format!("{field} contains unregistered entries"));
        }
        if kind == "tools" {
            r.add(
                "built-in tool collisions",
                actual.union(&declared).all(|key| !builtins.contains(key)),
                "",
            );
        }
    }
    if require_sdk || recorded["sdk"].is_object() {
        match capability_lists(recorded) {
            Err(e) => r.add("SDK registration", false, e),
            Ok(expected) => {
                let changed = drift(m, &expected);
                r.add("SDK registration", changed.is_empty(), &changed.join(", "));
            }
        }
    }
}

/// Static parser output and inert registration evidence for exactly the scanned snapshot.
pub struct Evidence<'a> {
    pub fingerprint: [u8; 32],
    pub recorded: Option<&'a Value>,
    pub require_sdk: bool,
    pub parser_complete: bool,
    pub api: &'a Api,
    pub imports: &'a [ImportSite],
    pub attributes: &'a [(String, usize, String)],
    pub operations: &'a [Site],
    pub builtins: &'a BTreeSet<String>,
    pub locales: Option<plugin_validate_locales::Report>,
}

pub fn validate_plugin_dir(
    manifest: &Value,
    files: &[File<'_>],
    complete: bool,
    review: &impl LocalReview,
    e: Evidence<'_>,
) -> (ValidationReport, ScanResult) {
    let mut r = check_manifest(manifest);
    let scan = scan_plugin(files, complete, review);
    r.add(
        "security scan",
        scan.verdict() != Verdict::Dangerous,
        &format!("{:?}", scan.verdict()),
    );
    if scan.verdict() == Verdict::Caution {
        r.warnings.push("manual review required".into());
    }
    if scan.verdict() == Verdict::Dangerous || scan.fingerprint() != e.fingerprint {
        r.add(
            "verified snapshot",
            false,
            "incomplete scan or mismatched registration evidence",
        );
        return (r, scan);
    }
    let has = |path: &str| files.iter().any(|f| f.path == path);
    let language = !manifest["provides_locales"].is_null()
        && files.iter().any(|f| f.path.starts_with("locales/"));
    r.add(
        "loadable",
        has("__init__.py") || has("desktop/plugin.js") || has("plugin.json") || language,
        "",
    );
    if let Some(locale) = e.locales {
        r.checks.extend(locale.checks);
        r.warnings.extend(locale.warnings);
    } else if language {
        r.add("language packs", false, "missing local validation");
    }
    if has("__init__.py") || e.require_sdk {
        r.add(
            "capability evidence",
            e.recorded.is_some_and(Value::is_object),
            "",
        );
    }
    check_capabilities(
        &mut r,
        manifest,
        e.recorded.unwrap_or(&Value::Null),
        e.builtins,
        e.require_sdk,
    );
    r.add("static analysis", e.parser_complete, "");
    let hits = core_override_findings(e.api, e.operations);
    r.add(
        "no core override",
        hits.is_empty(),
        &hits.iter().take(8).cloned().collect::<Vec<_>>().join("; "),
    );
    for list in [
        e.api.private_import_findings(e.imports),
        e.api.private_attributes(e.attributes),
    ] {
        r.warnings.extend(list.into_iter().take(10));
    }
    (r, scan)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Config {
        trust,
        tool_costs,
        spend_limit,
        cost_unit,
    }
}

crate::native::patterns::compiled!(UPPER_SNAKE_PATTERN, r#"^[A-Z][A-Z0-9_]*$"#);

crate::native::inputs::fields! {
    Kwargs {
        trusted_inbound,
    }
    Options {
        registration_shapes => {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        name || "",
    }
}

pub const PROBE_TIMEOUT: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        cost_unit || "credits",
        spend_limit || 0,
    }
    Manifest {
        config_schema,
        name || "",
        provides_model_providers,
        requires_env || [],
    }
    Spec {
        required,
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Bundle {
        tools,
    }
    Config {
        tool_costs,
    }
    Options {
        context_methods,
        kind,
    }
    Payload {
        error,
    }
    Recorded {
        commands,
        hooks,
        memory_tools,
        middleware,
        providers,
        tools,
        trusted_inbound,
    }
    Schema {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        error ["error"],
    }
    Returns {
        plugin_registration ["PluginRegistration"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        tool_costs,
        trust,
    }
    Manifest {
        kind,
        legacy_config_key,
    }
    Recorded {
        providers,
        tools || [],
    }
}

crate::native::inputs::assign! {
    Recorded {
        set_sdk ["sdk"],
    }
}

crate::native::inputs::checks! {
    Config {
        has_tool_costs ["tool_costs"] truthy,
        trust_is_untrusted ["trust"] eq => "untrusted",
    }
    Kwargs {
        has_trusted_inbound ["trusted_inbound"] truthy,
    }
    Manifest {
        kind_is_not_platform ["kind"] ne => "platform",
    }
    Recorded {
        has_providers ["providers"] truthy,
    }
}

crate::native::inputs::normalized! {
    Manifest {
        name_strip ["name"] trim true true => "",
        name_strip_lower ["name"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_and_env_have_independent_results() {
        let m = json!({"name":"demo","version":"1.0","description":"test","requires_env":["KEY_1",{"name":"bad"}],
            "config_schema":{"x":{"type":"str","required":"yes"}}});
        let r = check_manifest(&m);
        assert_eq!(r.failures(), ["config schema", "requires_env"]);
        assert_eq!(r.exit_code(), 1);
        assert!(requires_spec_valid(">=0.19, <1.0"));
        assert!(!requires_spec_valid(">=invalid"));
    }
}
