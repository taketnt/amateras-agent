//! Preview local migration steps on a copy. Version publication belongs to the
//! caller and is withheld when an omitted step requires review.
use super::{
    config_migrations_browser::{migrate_to_52, BrowserInputs},
    config_version_stamp::read_config_version_stamp,
};
use crate::tools::mcp::models::parse_boolish;
use serde_json::{json, Value};

pub const SUPPORT_FLOOR_VERSION: u64 = 12;
pub const LATEST_VERSION: u64 = 63;
const LEGACY: &[u64] = &[
    12, 14, 16, 17, 29, 33, 38, 39, 42, 43, 46, 50, 51, 52, 56, 58, 60,
];

#[derive(Default)]
pub struct MigrationInputs {
    pub browser: BrowserInputs,
    pub raw_config_text: String,
}

pub struct ConfigMigrationPlan {
    pub document: Value,
    pub doc_changed: bool,
    pub needs_write: bool,
    pub changes: Vec<u64>,
    pub review: Vec<u64>,
    pub stamp_to: Option<u64>,
    pub warnings: Vec<&'static str>,
}

pub fn compute_migration_stamp(
    current: Option<u64>,
    latest: u64,
    failed: Option<u64>,
) -> Option<u64> {
    match failed {
        None => Some(latest),
        Some(v) => current.map(|c| c.max(v.saturating_sub(1))),
    }
}

fn seeded_ttl(raw: &str) -> bool {
    let mut inside = false;
    let mut indent = None;
    for line in raw.lines() {
        let t = line.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t == line {
            inside = t.split('#').next().unwrap_or("").trim() == "prompt_caching:";
            indent = None;
            continue;
        }
        let n = line.len() - t.len();
        if inside && *indent.get_or_insert(n) == n {
            if let Some((ttl, note)) = t.strip_prefix("cache_ttl:").and_then(|s| s.split_once('#'))
            {
                return matches!(ttl.trim(), "5m" | "'5m'" | "\"5m\"")
                    && note.trim() == "use \"1h\" for long sessions with pauses between turns";
            }
        }
    }
    false
}

fn remove(value: &mut Value, key: &str) -> Option<Value> {
    value.as_object_mut()?.remove(key)
}

fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}

pub fn pending_lsp_defaults(doc: &Value) -> Value {
    let mut patch = json!({});
    if doc["lsp"]["enabled"] == true {
        patch["enabled"] = json!(false);
    }
    if doc["lsp"]["install_strategy"] == "auto" {
        patch["install_strategy"] = json!("manual");
    }
    patch
}

fn apply_step(v: u64, doc: &mut Value, inputs: &MigrationInputs) -> Result<bool, String> {
    for (version, path, old, new) in [
        (25, "/model_catalog/ttl_hours", 24, 1),
        (36, "/delegation/max_iterations", 50, 250),
        (37, "/delegation/max_concurrent_children", 3, 10),
        (44, "/curator/stale_after_days", 30, 14),
        (44, "/curator/archive_after_days", 90, 30),
        (53, "/agent/clarify_timeout", 3600, 90),
        (63, "/paste_collapse_threshold", 5, 50),
        (63, "/paste_collapse_threshold_fallback", 5, 50),
        (63, "/paste_collapse_char_threshold", 2000, 10000),
    ] {
        if v == version {
            if let Some(value) = doc.pointer_mut(path).filter(|x| x.as_i64() == Some(old)) {
                *value = json!(new);
            }
        }
    }
    match v {
        12 if doc.get("custom_providers").is_some() => return Ok(false),
        14 if doc["stt"].get("model").is_some() => {
            let model = doc["stt"]["model"].clone();
            let target = match doc["stt"]["provider"].as_str().unwrap_or("local") {
                "local" | "local_command" => "local",
                "openai" => "openai",
                _ => return Ok(false),
            };
            if target == "local"
                && !matches!(
                    model.as_str(),
                    Some(
                        "tiny.en"
                            | "tiny"
                            | "base.en"
                            | "base"
                            | "small.en"
                            | "small"
                            | "medium.en"
                            | "medium"
                            | "large-v1"
                            | "large-v2"
                            | "large-v3"
                            | "large"
                            | "distil-large-v2"
                            | "distil-medium.en"
                            | "distil-small.en"
                            | "distil-large-v3"
                            | "distil-large-v3.5"
                            | "large-v3-turbo"
                            | "turbo"
                    )
                )
            {
                return Ok(false);
            }
            if doc["stt"][target].is_null() {
                doc["stt"][target] = json!({});
            }
            let data = doc["stt"][target]
                .as_object_mut()
                .ok_or("invalid STT settings")?;
            data.entry("model").or_insert(model);
            remove(&mut doc["stt"], "model");
        }
        16 => {
            let overrides = doc["display"]["tool_progress_overrides"].clone();
            for (name, mode) in overrides.as_object().into_iter().flatten() {
                if !matches!(
                    name.as_str(),
                    "slack"
                        | "a2a"
                        | "teams"
                        | "msteams"
                        | "google_chat"
                        | "googlechat"
                        | "line"
                        | "cli"
                        | "api_server"
                ) {
                    continue;
                }
                let display = &mut doc["display"];
                if display["platforms"].is_null() {
                    display["platforms"] = json!({});
                }
                if !display["platforms"].is_object() {
                    return Err("invalid display platforms".into());
                }
                if display["platforms"][name].is_null() {
                    display["platforms"][name] = json!({});
                }
                display["platforms"][name]
                    .as_object_mut()
                    .ok_or("invalid platform")?
                    .entry("tool_progress")
                    .or_insert_with(|| mode.clone());
            }
        }
        17 if ["summary_provider", "summary_base_url", "summary_model"]
            .iter()
            .any(|&k| doc["compression"].get(k).is_some()) =>
        {
            return Ok(false)
        }
        21 | 23 => return Ok(false),
        29 => {
            for section in ["memory", "skills"] {
                if let Some(data) = doc.get_mut(section) {
                    if let Some(old) = remove(data, "write_mode") {
                        let Some(mode) = old.as_str() else {
                            return Ok(false);
                        };
                        if data["write_approval"] != true {
                            data["write_approval"] =
                                json!(mode.trim().eq_ignore_ascii_case("approve"));
                        }
                    }
                }
            }
        }
        31 | 32 => {
            if doc["agent"].is_null() {
                doc["agent"] = json!({});
            }
            if !doc["agent"].is_object() {
                return Err("invalid agent section".into());
            }
            let setting = &doc["agent"]["verify_on_stop"];
            if v == 31
                && (setting.is_null()
                    || setting
                        .as_str()
                        .is_some_and(|s| s.trim().eq_ignore_ascii_case("auto")))
                || v == 32 && setting == true
            {
                doc["agent"]["verify_on_stop"] = json!(false);
            }
        }
        33 => {
            if let Some(delegation) = doc.get_mut("delegation") {
                if let Some(old) = remove(delegation, "max_async_children")
                    .as_ref()
                    .and_then(number)
                {
                    if old
                        > number(&delegation["max_concurrent_children"])
                            .unwrap_or(3)
                            .max(3)
                    {
                        delegation["max_concurrent_children"] = json!(old);
                    }
                }
            }
        }
        34 if doc["display"].get("personality").is_some()
            || doc["agent"].get("system_prompt").is_some() =>
        {
            return Ok(false)
        }
        35 if doc["display"]["background_process_notifications"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("all")) =>
        {
            doc["display"]["background_process_notifications"] = json!("concise");
        }
        38 if doc["plugins"].get("enabled").is_some() => return Ok(false),
        39 => {
            for section in ["platform_toolsets", "known_builtin_toolsets"] {
                if let Some(map) = doc.get_mut(section).and_then(Value::as_object_mut) {
                    for list in map.values_mut().filter_map(Value::as_array_mut) {
                        list.retain(|s| s != "bfl");
                    }
                }
            }
        }
        40 if doc["model_catalog"]["ttl_hours"] == 1 => {
            remove(&mut doc["model_catalog"], "ttl_hours");
        }
        42 => {
            if let Some(cron) = doc.get_mut("cron") {
                remove(cron, "model_drift_guard");
            }
        }
        43 if doc["gateway"].get("multiplex_profile_allowlist").is_some() => return Ok(false),
        45 if doc.get("platform_toolsets").is_some() => return Ok(false),
        46 => {
            if let Some(servers) = doc.get_mut("mcp_servers").and_then(Value::as_object_mut) {
                for server in servers.values_mut() {
                    if parse_boolish(&server["disabled"], false) {
                        remove(server, "disabled");
                        server["enabled"] = json!(false);
                    }
                }
            }
        }
        47 if doc["compression"]["threshold_tokens"] == 256000 => {
            remove(&mut doc["compression"], "threshold_tokens");
        }
        48 | 49 if doc.get("terminal").is_some() => return Ok(false),
        50 => {
            if let Some(security) = doc.get_mut("security") {
                for key in [
                    "tirith_enabled",
                    "tirith_path",
                    "tirith_timeout",
                    "tirith_fail_open",
                ] {
                    remove(security, key);
                }
            }
        }
        51 => {
            if let Some(cron) = doc.get_mut("cron") {
                remove(cron, "bot_chat_delivery_timeout_seconds");
            }
        }
        52 => {
            let moved = migrate_to_52(doc, &inputs.browser)?;
            if moved.was_disabled {
                return Ok(false);
            }
        }
        54 if doc["prompt_caching"]["cache_ttl"] == "5m" && seeded_ttl(&inputs.raw_config_text) => {
            remove(&mut doc["prompt_caching"], "cache_ttl");
        }
        56 if doc.get("moa").is_some() => return Ok(false),
        57 if doc["delegation"]["max_iterations"] == 250 => {
            remove(&mut doc["delegation"], "max_iterations");
        }
        58 => {
            if doc["voice"].is_null() {
                doc["voice"] = json!({});
            }
            if !doc["voice"].is_object() {
                return Err("invalid voice section".into());
            }
            if doc["voice"]["voice_chat_mode"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty()
            {
                doc["voice"]["voice_chat_mode"] = json!("chained");
            }
        }
        59 | 61 => {
            let old = if v == 59 {
                "gpt-live-1"
            } else {
                "gpt-live-1.1"
            };
            if doc["voice"]["gpt_live"]["model"] == old {
                remove(&mut doc["voice"]["gpt_live"], "model");
            }
        }
        60 => {
            let changes = pending_lsp_defaults(doc);
            for (name, value) in changes.as_object().into_iter().flatten() {
                doc["lsp"][name] = value.clone();
            }
        }
        _ => (),
    }
    Ok(true)
}

pub fn plan_migrations(
    raw: &Value,
    target: u64,
    inputs: &MigrationInputs,
) -> Result<ConfigMigrationPlan, String> {
    if !raw.is_object() || !(SUPPORT_FLOOR_VERSION..=LATEST_VERSION).contains(&target) {
        return Err("unsupported migration input".into());
    }
    let (stamp, _) = read_config_version_stamp(Ok(Some(raw)), target, true)?;
    if stamp.is_some_and(|v| v < SUPPORT_FLOOR_VERSION || v > target) {
        return Err("unsupported configuration version".into());
    }
    let mut document = raw.clone();
    let mut changes = vec![];
    let mut review = vec![];
    for v in SUPPORT_FLOOR_VERSION..=target {
        if stamp.is_none() && !LEGACY.contains(&v)
            || stamp.is_some_and(|version| v <= version) && !matches!(v, 46 | 50)
        {
            continue;
        }
        let mut candidate = document.clone();
        if !apply_step(v, &mut candidate, inputs)? {
            review.push(v);
        } else if candidate != document {
            changes.push(v);
            document = candidate;
        }
    }
    let doc_changed = document != *raw;
    let mut warnings = Vec::new();
    if !review.is_empty() {
        warnings.push("manual migration review required before writing the configuration");
    }
    let stamp_to = review.is_empty().then_some(target);
    Ok(ConfigMigrationPlan {
        document,
        doc_changed,
        needs_write: review.is_empty() && (doc_changed || stamp != stamp_to),
        changes,
        review,
        stamp_to,
        warnings,
    })
}

pub fn migration_due_for_doc(raw: &Value, latest: u64) -> Result<bool, String> {
    let plan = plan_migrations(raw, latest, &MigrationInputs::default())?;
    Ok(plan.needs_write || !plan.review.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unversioned_preserves_security_and_runs_legacy_steps() {
        let raw = json!({"mcp_servers":{"demo":{"disabled":"yes","enabled":true}},
            "memory":{"write_mode":"approve"},"lsp":{"enabled":true,"install_strategy":"auto"}});
        let plan = plan_migrations(&raw, 63, &MigrationInputs::default()).unwrap();
        assert_eq!(raw["mcp_servers"]["demo"]["enabled"], true);
        assert_eq!(plan.document["mcp_servers"]["demo"]["enabled"], false);
        assert_eq!(plan.document["memory"]["write_approval"], true);
        assert_eq!(plan.document["lsp"]["install_strategy"], "manual");
    }

    #[test]
    fn reject_unreadable_or_future_and_withhold_unsafe_stamp() {
        for version in [11, 64] {
            assert!(plan_migrations(
                &json!({"_config_version":version}),
                63,
                &MigrationInputs::default()
            )
            .is_err());
        }
        let plan = plan_migrations(
            &json!({"_config_version":51,"browser":{"backend":"off"}}),
            63,
            &MigrationInputs::default(),
        )
        .unwrap();
        assert!(plan.review.contains(&52));
        assert_eq!(plan.document["browser"]["backend"], "off");
        assert_eq!(plan.stamp_to, None);
        assert!(!plan.needs_write);
    }

    #[test]
    fn independent_repairs_run_even_when_current() {
        let raw = json!({"_config_version":63,"security":{"tirith_timeout":2},"paste_collapse_threshold":5});
        let plan = plan_migrations(&raw, 63, &MigrationInputs::default()).unwrap();
        assert_eq!(plan.changes, [50]);
        assert_eq!(plan.document["paste_collapse_threshold"], 5);
        assert!(!migration_due_for_doc(&plan.document, 63).unwrap());
    }
}
