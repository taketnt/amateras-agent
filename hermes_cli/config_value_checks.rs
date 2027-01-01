//! Non-mutating diagnostics for voice modes, timezones and quoted containers.
use super::config_issues::{issue, ConfigIssue};
use crate::cron::jobs_time::normalize_timezone;
use serde_json::Value;
use std::collections::BTreeMap;

pub fn validate_voice(config: &Value, issues: &mut Vec<ConfigIssue>) {
    for (key, first, second, hint) in [
        (
            "auto_tts_mode",
            "all",
            "voice_only",
            "Set voice.auto_tts_mode to all (every reply) or voice_only (after voice input)",
        ),
        (
            "submit_mode",
            "direct",
            "draft",
            "Set voice.submit_mode to direct (submit immediately) or draft (edit before sending)",
        ),
    ] {
        let Some(value) = config["voice"].get(key) else {
            continue;
        };
        if !value.as_str().is_some_and(|s| {
            s.trim().eq_ignore_ascii_case(first) || s.trim().eq_ignore_ascii_case(second)
        }) {
            issue(
                issues,
                "error",
                &format!("voice.{key} must be '{first}' or '{second}'"),
                hint,
            );
        }
    }
}

pub fn validate_timezone(config: &Value, issues: &mut Vec<ConfigIssue>) {
    let roots = [
        "/usr/share/zoneinfo/UTC",
        "/usr/share/lib/zoneinfo/UTC",
        "/usr/lib/zoneinfo/UTC",
    ];
    timezone_with(config, issues, |name| {
        if name == "UTC" {
            roots.iter().any(|p| std::path::Path::new(p).is_file())
        } else {
            normalize_timezone(&Value::String(name.into())).is_ok()
        }
    });
}

pub fn timezone_with(
    config: &Value,
    issues: &mut Vec<ConfigIssue>,
    can_load: impl Fn(&str) -> bool,
) {
    let Some(value) = config.get("timezone").filter(|v| !v.is_null()) else {
        return;
    };
    let message = match value.as_str().map(str::trim) {
        None => "timezone must be an IANA zone name string",
        Some("") => return,
        Some(name) if !can_load("UTC") || can_load(name) => return,
        Some(_) => "timezone is not a valid IANA zone name",
    };
    issue(
        issues,
        "error",
        message,
        "Use an IANA zone such as Asia/Tokyo. Invalid zones can cause the agent and cron to \
         use server-local time. AMATERAS_TIMEZONE overrides this key.",
    );
}

pub fn container_slots(defaults: &Value) -> BTreeMap<String, &'static str> {
    fn walk(node: &Value, prefix: &str, slots: &mut BTreeMap<String, &'static str>) {
        if let Some(fields) = node.as_object() {
            for (key, child) in fields {
                let path = format!("{prefix}{key}");
                if child.is_object() {
                    walk(child, &format!("{path}."), slots);
                    slots.insert(path, "mapping");
                } else if child.is_array() {
                    slots.insert(path, "list");
                }
            }
        }
    }
    let mut slots = BTreeMap::new();
    walk(defaults, "", &mut slots);
    for (key, kind) in [
        ("custom_providers", "list"),
        ("providers", "mapping"),
        ("model.aliases", "mapping"),
        ("model_aliases", "mapping"),
        ("plugins.enabled", "list"),
        ("plugins.disabled", "list"),
        ("model_catalog.excluded_providers", "list"),
    ] {
        slots.insert(key.into(), kind);
    }
    slots
}

pub fn looks_structured_value(value: &str) -> bool {
    if value.trim_start().starts_with(['[', '{']) {
        return true;
    }
    value.contains('\n')
        && value.lines().any(|line| {
            let item = line.trim();
            item == "-"
                || item.starts_with("- ")
                || item.split_once(": ").is_some_and(|(key, _)| {
                    !key.is_empty() && !key.contains(' ') && !key.starts_with('#')
                })
                || item
                    .strip_suffix(':')
                    .is_some_and(|key| !key.is_empty() && !key.contains(' '))
        })
}

/// The supplied safe YAML reader handles non-JSON syntax. Invalid YAML,
/// ordinary scalar settings and readers that accept strings are skipped.
pub fn validate_quoted_containers(
    config: &Value,
    defaults: &Value,
    issues: &mut Vec<ConfigIssue>,
    safe_yaml: impl Fn(&str) -> Option<Value>,
) {
    for (key, kind) in container_slots(defaults) {
        if matches!(key.as_str(), "agent.disabled_toolsets" | "skills.disabled") {
            continue;
        }
        let Some(text) = key
            .split('.')
            .try_fold(config, |node, segment| node.get(segment))
            .and_then(Value::as_str)
            .filter(|s| looks_structured_value(s))
        else {
            continue;
        };
        let parsed = serde_json::from_str::<Value>(text)
            .ok()
            .or_else(|| safe_yaml(text));
        if parsed.is_some_and(|v| v.is_array() || v.is_object()) {
            issue(
                issues,
                "warning",
                &format!("{key} is a quoted string instead of a YAML {kind} and will be ignored"),
                &format!(
                    "Use amateras config set {key} <{kind}> or remove the quotes in config.yaml"
                ),
            );
        }
    }
}

fn populated(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.trim().is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

fn validate_entry(entry: &Value, label: &str, provider: bool, issues: &mut Vec<ConfigIssue>) {
    let (fields, severity, hint) = if provider {
        (
            ["name", "base_url"],
            "warning",
            "Provide a name and base_url for each custom provider",
        )
    } else {
        (
            ["provider", "model"],
            "error",
            "Provide a provider and model for each fallback",
        )
    };
    if !entry.is_object() {
        issue(
            issues,
            severity,
            &format!("{label} should be a mapping"),
            hint,
        );
        return;
    }
    for field in fields {
        if !populated(&entry[field]) {
            issue(
                issues,
                "warning",
                &format!("{label} is missing '{field}'"),
                hint,
            )
        }
    }
}

/// Diagnostics contain fixed field names and numeric offsets only.
pub fn validate_config_structure(config: &Value, defaults: &Value) -> Vec<ConfigIssue> {
    let mut issues = Vec::new();
    if !config.is_object() {
        issue(
            &mut issues,
            "error",
            "Configuration must be a mapping",
            "Use key: value entries",
        );
        return issues;
    }
    validate_voice(config, &mut issues);
    validate_timezone(config, &mut issues);
    issues.extend(super::config_schema::validate_registered_sections(config));
    let cp = &config["custom_providers"];
    let fields = ["base_url", "api_key", "rate_limit_delay", "api_mode"];
    if let Some(items) = cp.as_array() {
        for (i, item) in items.iter().enumerate() {
            validate_entry(item, &format!("custom_providers[{i}]"), true, &mut issues)
        }
    } else if !cp.is_null() {
        issue(
            &mut issues,
            "error",
            "custom_providers must be a YAML list",
            "Start each entry with '- name:'",
        );
        if fields.iter().any(|f| cp.get(f).is_some()) {
            issue(
                &mut issues,
                "warning",
                "Provider fields occur outside a list item",
                "Indent provider fields under the corresponding list item",
            )
        }
    }
    let fallback = &config["fallback_model"];
    if let Some(items) = fallback.as_array() {
        for (i, item) in items.iter().enumerate() {
            validate_entry(item, &format!("fallback_model[{i}]"), false, &mut issues)
        }
    } else if !fallback.is_null() && (!fallback.is_object() || populated(fallback)) {
        validate_entry(fallback, "fallback_model", false, &mut issues)
    }
    if cp.get("fallback_model").is_some() && config.get("fallback_model").is_none() {
        issue(
            &mut issues,
            "error",
            "fallback_model nested inside custom_providers",
            "Move fallback_model to the root",
        )
    }
    if populated(cp) && !populated(&config["model"]) {
        issue(
            &mut issues,
            "warning",
            "custom_providers defined without a model",
            "Set model.provider and model.default",
        )
    }
    for field in fields {
        if config.get(field).is_some() && defaults.get(field).is_none() {
            issue(
                &mut issues,
                "warning",
                &format!("Misplaced root field '{field}'"),
                "Move it under model or the corresponding provider",
            )
        }
    }
    validate_quoted_containers(config, defaults, &mut issues, |s| {
        super::config_backend::parse_value(s).ok()
    });
    issues
}

crate::hermes_cli::config::readers! {
    Config {
        timezone,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        timezone ["timezone"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        timezone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn voice_modes_ignore_case_but_reject_wrong_types() {
        let mut issues = vec![];
        validate_voice(
            &json!({"voice":{"auto_tts_mode":" Voice_ONLY ", "submit_mode":"DRAFT"}}),
            &mut issues,
        );
        assert!(issues.is_empty());
        validate_voice(
            &json!({"voice":{"auto_tts_mode":null, "submit_mode":true}}),
            &mut issues,
        );
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|e| e.severity == "error"));
    }

    #[test]
    fn no_zone_database_skips_names_but_not_type_checks() {
        let mut issues = vec![];
        let cfg = json!({"timezone":"Not/AZone"});
        timezone_with(&cfg, &mut issues, |_| false);
        timezone_with(&json!({"timezone":" "}), &mut issues, |_| false);
        assert!(issues.is_empty());
        timezone_with(&cfg, &mut issues, |s| s == "UTC");
        timezone_with(&json!({"timezone":123}), &mut issues, |_| false);
        assert_eq!(issues.len(), 2);
    }

    #[test]
    fn container_findings_skip_accepted_lists_and_malformed_values() {
        let defaults = json!({"skills":{"disabled":[]}, "section":{"options":{}}});
        let raw = json!({
            "skills":{"disabled":"[1]"}, "section":{"options":"a: 1\nb: 2"},
            "plugins":{"enabled":"[1]", "disabled":"[broken"}
        });
        let mut issues = vec![];
        validate_quoted_containers(&raw, &defaults, &mut issues, |text| {
            (text == "a: 1\nb: 2").then(|| json!({"a":1, "b":2}))
        });
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|e| e.severity == "warning"));
        assert!(!looks_structured_value("-5"));
        assert!(!looks_structured_value("--flag"));
        assert!(looks_structured_value("- a\n- b"));
    }
}
