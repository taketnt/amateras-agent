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
