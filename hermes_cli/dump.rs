//! Diagnostic output built from public local facts and credential presence bits only.
use super::{
    credential_presence::pool_provider_for_env,
    gateway_status_notes::{gateway_manager_label, GatewayRuntimeSnapshot},
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const INTERESTING: &[(&str, &str)] = &[
    ("agent", "max_turns"),
    ("agent", "gateway_timeout"),
    ("agent", "session_stall_timeout"),
    ("agent", "sanitizer_heal_escalation_threshold"),
    ("agent", "tool_use_enforcement"),
    ("agent", "execution_guidance"),
    ("terminal", "backend"),
    ("terminal", "docker_image"),
    ("terminal", "persistent_shell"),
    ("browser", "allow_private_urls"),
    ("compression", "enabled"),
    ("compression", "threshold"),
    ("display", "streaming"),
    ("display", "skin"),
    ("display", "show_reasoning"),
    ("privacy", "redact_pii"),
    ("tts", "provider"),
];

pub fn get_model_and_provider(config: &Value) -> (&str, &str) {
    let m = &config["model"];
    let model = m
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            ["default", "model", "name"]
                .iter()
                .find_map(|k| m[*k].as_str().filter(|s| !s.is_empty()))
        })
        .unwrap_or("(not set)");
    (
        model,
        m["provider"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("(auto)"),
    )
}

pub fn cron_summary(jobs: Option<&Value>) -> String {
    let Some(doc) = jobs else { return "0".into() };
    let Some(rows) = doc["jobs"].as_array() else {
        return "(error reading)".into();
    };
    let active = rows.iter().filter(|r| r["enabled"] != false).count();
    format!("{active} active / {} total", rows.len())
}

fn clean(text: &str, redact: &impl Fn(&str) -> String) -> String {
    redact(text)
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}

pub fn fallback_debug_projection(value: &Value, redact: &impl Fn(&str) -> String) -> Vec<Value> {
    let entries = value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(value));
    entries
        .iter()
        .filter(|e| e.is_object())
        .map(|e| {
            let mut item = json!({});
            for key in ["provider", "model", "api_mode", "key_env", "api_key_env"] {
                if let Some(v) = e[key].as_str() {
                    item[key] = json!(clean(v, redact));
                }
            }
            if e["max_tokens"].is_number() {
                item["max_tokens"] = e["max_tokens"].clone();
            }
            if e["api_key"].as_str().is_some_and(|s| !s.is_empty()) {
                item["credential_source"] = json!("inline");
            }
            if e["base_url"].is_string() {
                item["base_url"] = json!("[configured]");
            }
            item
        })
        .collect()
}

pub fn config_overrides(
    config: &Value,
    defaults: &Value,
    redact: &impl Fn(&str) -> String,
) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    for &(section, key) in INTERESTING {
        let v = &config[section][key];
        if v.is_null() || *v == defaults[section][key] {
            continue;
        }
        let text = if let Some(s) = v.as_str() {
            clean(s, redact)
        } else if v.is_boolean() || v.is_number() {
            v.to_string()
        } else {
            "[configured]".into()
        };
        result.insert(format!("{section}.{key}"), text);
    }
    let tools = &config["toolsets"];
    if tools.is_array() && *tools != defaults["toolsets"] {
        result.insert("toolsets".into(), toolset_list(config, redact));
    }
    let fallbacks = fallback_debug_projection(&config["fallback_providers"], redact);
    if !fallbacks.is_empty() {
        result.insert("fallback_providers".into(), json!(fallbacks).to_string());
    }
    result
}

fn toolset_list(c: &Value, redact: &impl Fn(&str) -> String) -> String {
    let names: Vec<_> = c["toolsets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| clean(name, redact))
        .collect();
    if names.is_empty() {
        "(default)".into()
    } else {
        names.join(", ")
    }
}

#[derive(Default)]
pub struct Facts {
    pub profile: String,
    pub display_home: String,
    pub os: String,
    pub version: String,
    pub gateway: Option<GatewayRuntimeSnapshot>,
    pub skills: usize,
    pub platform_names: BTreeSet<String>,
    pub configured_keys: BTreeSet<String>,
    pub dotenv_keys: BTreeSet<String>,
    pub pool_providers: BTreeSet<String>,
}

pub fn run_dump(
    facts: &Facts,
    config: &Value,
    defaults: &Value,
    jobs: Option<&Value>,
    redact: &impl Fn(&str) -> String,
) -> String {
    let safe = |s: &str| clean(s, redact);
    let (model, provider) = get_model_and_provider(config);
    let gateway = facts
        .gateway
        .as_ref()
        .map(|g| {
            if !g.service_running && g.gateway_pids.is_empty() {
                format!("stopped ({})", safe(&g.manager))
            } else {
                let pid = g
                    .gateway_pids
                    .first()
                    .map(|p| format!(", pid {p}"))
                    .unwrap_or_default();
                format!("running ({}{pid})", safe(gateway_manager_label(g)))
            }
        })
        .unwrap_or_else(|| "unknown".into());
    let mut lines = vec![
        "--- amateras dump ---".into(),
        format!("version: {}", safe(&facts.version)),
        format!("os: {}", safe(&facts.os)),
        format!("profile: {}", safe(&facts.profile)),
        format!("amateras_home: {}", safe(&facts.display_home)),
        format!("model: {}", safe(model)),
        format!("provider: {}", safe(provider)),
        format!(
            "terminal: {}",
            safe(config["terminal"]["backend"].as_str().unwrap_or("local"))
        ),
        "api_keys:".into(),
    ];
    for key in [
        "OPENROUTER_API_KEY",
        "ANTHROPIC_API_KEY",
        "AZURE_FOUNDRY_API_KEY",
    ] {
        let label = pool_provider_for_env(key);
        let status = if facts.configured_keys.contains(key) {
            if facts.dotenv_keys.contains(key) {
                "set"
            } else {
                "set (shell only)"
            }
        } else if facts.pool_providers.contains(label) {
            "set (auth pool)"
        } else {
            "not set"
        };
        lines.push(format!("  {label:<20} {status}"));
    }
    let platforms = crate::gateway::platform_registry::SUPPORTED
        .into_iter()
        .filter(|s| *s != "api_server" && facts.platform_names.contains(*s))
        .collect::<Vec<_>>()
        .join(", ");
    lines.extend([
        "features:".into(),
        format!("  toolsets: {}", toolset_list(config, redact)),
        format!(
            "  mcp_servers: {}",
            config["mcp"]["servers"].as_object().map_or(0, |m| m.len())
        ),
        format!(
            "  memory_provider: {}",
            safe(config["memory"]["provider"].as_str().unwrap_or("built-in"))
        ),
        format!("  gateway: {gateway}"),
        format!(
            "  platforms: {}",
            if platforms.is_empty() {
                "none"
            } else {
                &platforms
            }
        ),
        format!("  cron_jobs: {}", cron_summary(jobs)),
        format!("  skills: {}", facts.skills),
    ]);
    let overrides = config_overrides(config, defaults, redact);
    if !overrides.is_empty() {
        lines.push("config_overrides:".into());
        lines.extend(overrides.into_iter().map(|(k, v)| format!("  {k}: {v}")));
    }
    lines.push("--- end dump ---".into());
    lines.join("\n")
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_ENV", InputType::Text, None)]
};

crate::hermes_cli::config::readers! {
    Config {
        model => "",
        toolsets => [],
        fallback_providers => [],
        terminal_backend ["terminal", "backend"] => "local",
        mcp_servers ["mcp", "servers"] => {},
        memory_provider ["memory", "provider"] => "",
    }
    ModelCfg {
        default,
        model,
        name,
        provider,
    }
}

pub fn lookup_platform_env_vars(key: &str) -> Option<&'static str> {
    match key {
        "telegram" => Some("TELEGRAM_BOT_TOKEN"),
        "discord" => Some("DISCORD_BOT_TOKEN"),
        "slack" => Some("SLACK_BOT_TOKEN"),
        "whatsapp" => Some("WHATSAPP_ENABLED"),
        "signal" => Some("SIGNAL_HTTP_URL"),
        "email" => Some("EMAIL_ADDRESS"),
        "sms" => Some("TWILIO_ACCOUNT_SID"),
        "matrix" => Some("MATRIX_HOMESERVER_URL"),
        "mattermost" => Some("MATTERMOST_URL"),
        _ => None,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model_or_name ["default", "model", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        fallback_providers => [],
        mcp => {},
        memory => {},
        model => "",
        terminal => {},
        toolsets => [],
    }
    ModelCfg {
        default_field ["default"],
        model,
        name,
        provider,
    }
}

crate::native::inputs::assign! {
    Overrides {
        set_fallback_providers ["fallback_providers"],
        set_toolsets ["toolsets"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_credentials_and_unknown_fields() {
        let c = json!({"model":"small","fallback_providers":[{"api_key":"hidden1","base_url":"hidden2","headers":"hidden3"}]});
        let output = run_dump(&Facts::default(), &c, &json!({}), None, &str::to_owned);
        assert!(output.contains("inline") && !output.contains("hidden"));
        assert_eq!(
            cron_summary(Some(&json!({"jobs":[{},{"enabled":false}]}))),
            "1 active / 2 total"
        );
    }
}
