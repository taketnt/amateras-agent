//! Configuration diagnostics over local snapshots. Never log values or copy credentials.
use super::doctor_report::{Finding, Report};
use super::mcp_security::validate_mcp_server_entry;
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::{json, Value};

pub fn collect_deprecated_config_keys(raw: &Value) -> Vec<(String, &'static str)> {
    [
        ("display", "tool_progress_overrides", "display.platforms"),
        (
            "delegation",
            "max_async_children",
            "delegation.max_concurrent_children",
        ),
        ("compression", "summary_model", "auxiliary.compression"),
        ("compression", "summary_provider", "auxiliary.compression"),
        ("compression", "summary_base_url", "auxiliary.compression"),
    ]
    .into_iter()
    .filter(|(group, key, _)| raw[*group].get(*key).is_some())
    .map(|(group, key, dest)| (format!("{group}.{key}"), dest))
    .collect()
}

pub fn collect_deprecated_env_vars(env: &Value) -> Vec<(&'static str, &'static str)> {
    [
        ("AMATERAS_TOOL_PROGRESS", "display.tool_progress"),
        ("AMATERAS_TOOL_PROGRESS_MODE", "display.tool_progress"),
        ("TERMINAL_CWD", "terminal.cwd"),
        ("MESSAGING_CWD", "terminal.cwd"),
    ]
    .into_iter()
    .filter(|(key, _)| {
        !env[*key].is_null() && env[*key].as_str().is_none_or(|s| !s.trim().is_empty())
    })
    .collect()
}

fn stale(raw: &Value) -> impl Iterator<Item = &'static str> + '_ {
    ["provider", "base_url"]
        .into_iter()
        .filter(|k| raw[*k].is_string())
}

pub fn max_iterations_ghost(raw: &Value, env: &Value) -> bool {
    let cfg = if raw["agent"]["max_turns"].is_null() {
        &raw["max_turns"]
    } else {
        &raw["agent"]["max_turns"]
    };
    let old = &env["AMATERAS_MAX_ITERATIONS"];
    let text = |v: &Value| {
        v.as_str()
            .map_or_else(|| v.to_string(), |s| s.trim().to_owned())
    };
    !cfg.is_null() && !old.is_null() && text(cfg) != text(old)
}

/// Applies only to the caller's staged documents. The caller owns authorization and atomic publication.
pub fn repair_drift(raw: &mut Value, env: &mut Value) -> usize {
    let keys: Vec<_> = stale(raw).collect();
    let mut fixed = 0;
    if !keys.is_empty()
        && (raw["model"].is_object() || raw["model"].is_string() || raw["model"].is_null())
    {
        if !raw["model"].is_object() {
            raw["model"] = match raw["model"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(m) => json!({"default":m}),
                None => json!({}),
            };
        }
        for key in keys {
            let value = raw
                .as_object_mut()
                .and_then(|o| o.remove(key))
                .unwrap_or_default();
            if raw["model"][key].is_null() || raw["model"][key] == "" {
                raw["model"][key] = value;
            }
        }
        fixed += 1;
    }
    if max_iterations_ghost(raw, env) {
        if let Some(o) = env.as_object_mut() {
            o.remove("AMATERAS_MAX_ITERATIONS");
            fixed += 1;
        }
    }
    fixed
}

pub fn check_config(report: &mut Report, raw: &Value, env: &Value) -> Finding {
    let mut f = Finding::default();
    if !raw.is_object() {
        report.fail_and_issue(
            "Configuration",
            "invalid root",
            "Check config.yaml syntax",
            &mut f.manual_issues,
        );
        return f;
    }
    for (key, dest) in collect_deprecated_config_keys(raw) {
        report.check_warn(&key, &format!("use {dest}"));
    }
    for (key, dest) in collect_deprecated_env_vars(env) {
        report.check_warn(key, &format!("use {dest}"));
    }
    if stale(raw).next().is_some() {
        report.check_warn("Root provider or base_url", "move into model");
        f.issues.push("Move obsolete root keys into model".into());
    }
    if max_iterations_ghost(raw, env) {
        report.check_warn("AMATERAS_MAX_ITERATIONS", "overrides max_turns");
        f.issues.push("Remove stale AMATERAS_MAX_ITERATIONS".into());
    }
    for key in [
        "agent",
        "model",
        "auxiliary",
        "mcp_servers",
        "gateway",
        "plugins",
    ] {
        if !(raw[key].is_null() || raw[key].is_object() || (key == "model" && raw[key].is_string()))
        {
            report.fail_and_issue(
                key,
                "invalid section type",
                &format!("Review {key} configuration"),
                &mut f.manual_issues,
            );
        }
    }
    let selections = std::iter::once(&raw["model"]).chain(
        raw["auxiliary"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.values()),
    );
    for cfg in selections {
        if let Some(p) = cfg["provider"].as_str() {
            let id = p.trim().to_ascii_lowercase();
            if !matches!(id.as_str(), "" | "auto") && !ADOPTED_PROVIDERS.contains(&id.as_str()) {
                report.fail_and_issue(
                    "Unsupported provider",
                    "",
                    "Select an adopted provider",
                    &mut f.manual_issues,
                );
            }
        } else if !cfg["provider"].is_null() {
            report.fail_and_issue(
                "Provider must be text",
                "",
                "Check model provider",
                &mut f.manual_issues,
            );
        }
    }
    for (name, entry) in raw["mcp_servers"].as_object().into_iter().flatten() {
        if !validate_mcp_server_entry(name, entry).is_empty() {
            report.check_warn("MCP server", "requires security review");
            f.manual_issues
                .push("Review MCP server configuration before use".into());
        }
    }
    f
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_MANAGED_DIR", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    RawConfig {
        plugins,
        model,
        agent,
        max_turns,
        custom_providers,
        providers,
    }
    LoadConfigReadonly {
        compression_micro_compact ["compression", "micro_compact"],
    }
    Cfg {
        providers,
        model,
    }
    ModelCfg {
        provider,
        key_env,
        api_key,
        base_url,
    }
    AgentCfg {
        max_turns,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        provider || "",
    }
    Entry {
        api,
        base_url,
        name || "",
        url || "",
    }
    Record {
        channel,
        path,
    }
    Results {
        failed_step,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        base_url || "",
        provider || "",
    }
    ModelSection {
        base_url || "",
        default_field ["default"],
        model || "",
        provider || "",
    }
    Runtime {
        command,
        provider,
    }
}

crate::native::inputs::required! {
    Results {
        failed_step,
        failed_warning,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Entry {
        api_or_base_url_or_url ["api", "base_url", "url"],
    }
    Owed {
        failed_warning_or_error ["failed_warning", "error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        max_turns,
    }
    Cfg {
        providers,
    }
    Entry {
        provider_key || "",
    }
    ModelCfg {
        key_env || "",
    }
    Owed {
        error,
        failed_warning,
    }
    Plugins {
        enabled,
    }
    RawConfig {
        agent,
        custom_providers,
        max_turns,
        model,
        plugins,
        providers,
    }
}

crate::native::inputs::checks! {
    Results {
        failed_step_is_not_null ["failed_step"] ne => null,
    }
    Runtime {
        has_command ["command"] truthy,
    }
}

crate::native::inputs::normalized! {
    Block {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Entry {
        name_strip ["name"] trim true true => "",
        provider_key_strip ["provider_key"] trim true true => "",
    }
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
        key_env_strip ["key_env"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    ModelSection {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip ["provider"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_preserves_explicit_provider_and_is_idempotent() {
        let mut raw =
            json!({"provider":"legacy","model":{"provider":"custom"},"agent":{"max_turns":8}});
        let mut env = json!({"AMATERAS_MAX_ITERATIONS":"9"});
        assert_eq!(repair_drift(&mut raw, &mut env), 2);
        assert_eq!(raw["model"]["provider"], "custom");
        assert_eq!(repair_drift(&mut raw, &mut env), 0);
        assert!(!max_iterations_ghost(
            &raw,
            &json!({"AMATERAS_MAX_ITERATIONS":" 8 "})
        ));
    }

    #[test]
    fn warnings_do_not_echo_values() {
        let mut r = Report::default();
        let doc =
            json!({"model":{"provider":"private-value"},"compression":{"summary_model":null}});
        assert_eq!(collect_deprecated_config_keys(&doc).len(), 1);
        assert_eq!(
            check_config(&mut r, &doc, &Value::Null).manual_issues.len(),
            1
        );
        assert!(!r.lines.join("").contains("private-value"));
    }
}
