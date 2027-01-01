//! Construct a fresh child environment from a small group of OS settings.
//! Treat profile-declared credentials as sensitive even under unusual names.
use super::terminal_scope::Variables;
use serde_json::Value;
use std::collections::BTreeSet;

pub const ACTIVE_VENV_MARKER_VARS: [&str; 3] = ["VIRTUAL_ENV", "CONDA_PREFIX", "PYTHONHOME"];
pub const GATEWAY_PROFILE_PIN_ENV: &str = "AMATERAS_GATEWAY_PROFILE_PIN";
pub fn carry_gateway_profile_pin(env: &mut Variables) {
    if env
        .get("AMATERAS_SUPERVISED_CHILD")
        .is_some_and(|v| !v.is_empty())
        || env
            .get("AMATERAS_GATEWAY_EXTERNAL_SUPERVISOR")
            .is_some_and(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            })
    {
        env.insert(GATEWAY_PROFILE_PIN_ENV.into(), "1".into());
    }
}
pub fn strip_supervised_process_identity(env: &mut Variables) {
    carry_gateway_profile_pin(env);
    env.retain(|k, _| {
        !matches!(
            k.to_ascii_uppercase().as_str(),
            "AMATERAS_LAUNCHD_LABEL"
                | "AMATERAS_GATEWAY_EXTERNAL_SUPERVISOR"
                | "NOTIFY_SOCKET"
                | "WATCHDOG_USEC"
                | "WATCHDOG_PID"
                | "AMATERAS_SERVE_HEADLESS"
                | "AMATERAS_SUPERVISED_CHILD"
        )
    });
}
pub fn is_profile_gate_env(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    [
        "GATEWAY_",
        "SLACK_",
        "A2A_",
        "LINE_",
        "TEAMS_",
        "GOOGLE_CHAT_",
        "GOOGLECHAT_",
        "MSTEAMS_",
    ]
    .iter()
    .any(|p| key.starts_with(*p))
        && [
            "_ALLOWED_",
            "_ALLOW_ALL_",
            "_ALLOW_FROM",
            "_ALLOW_BOTS",
            "_ALLOW_PUBLIC_",
            "_IGNORED_CHANNELS",
            "_NO_THREAD_CHANNELS",
            "_FREE_RESPONSE_CHANNELS",
            "_BACKFILL_CHANNELS",
            "_GROUP_ALLOWED",
        ]
        .iter()
        .any(|p| key.contains(*p))
}
pub fn strip_profile_gate_env(env: &mut Variables) {
    env.retain(|k, _| !is_profile_gate_env(k))
}
pub fn config_declared_key_envs(config: &Value) -> BTreeSet<String> {
    fn collect(v: &Value, out: &mut BTreeSet<String>) {
        match v {
            Value::Array(items) => {
                for child in items {
                    collect(child, out)
                }
            }
            Value::Object(obj) => {
                for (name, child) in obj {
                    let field = name.replace(['-', '_'], "").to_ascii_lowercase();
                    if let Some(s) = child.as_str() {
                        let raw = s.trim();
                        let credential = [
                            "key",
                            "token",
                            "password",
                            "secret",
                            "credential",
                            "authorization",
                        ]
                        .iter()
                        .any(|k| field.contains(*k));
                        if credential || raw.starts_with('$') {
                            let name = raw
                                .trim_start_matches('$')
                                .trim_start_matches('{')
                                .trim_end_matches('}')
                                .split(':')
                                .next()
                                .unwrap_or("");
                            if !name.is_empty()
                                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                            {
                                out.insert(name.to_ascii_uppercase());
                            }
                        }
                    }
                    collect(child, out)
                }
            }
            _ => {}
        }
    }
    let mut keys = BTreeSet::new();
    collect(config, &mut keys);
    keys
}
pub fn is_always_strip(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    key.starts_with("OP_")
        || key.starts_with("AMATERAS_")
        || key.starts_with("GATEWAY_")
        || is_profile_gate_env(&key)
        || [
            "KEY",
            "TOKEN",
            "SECRET",
            "COOKIE",
            "AUTH",
            "PASSWORD",
            "PASSWD",
            "CREDENTIAL",
            "SESSION",
            "PROXY",
            "SSH_",
            "AWS_",
            "AZURE_",
            "GITHUB_",
        ]
        .iter()
        .any(|s| key.contains(*s))
}
pub fn child_environment(source: &Variables, config: &Value) -> Variables {
    let denied = config_declared_key_envs(config);
    let mut out = Variables::new();
    for (key, value) in source {
        let name = key.to_ascii_uppercase();
        if denied.contains(&name) || is_always_strip(&name) || value.chars().any(char::is_control) {
            continue;
        }
        if matches!(
            name.as_str(),
            "PATH"
                | "HOME"
                | "USER"
                | "LOGNAME"
                | "SHELL"
                | "LANG"
                | "LC_ALL"
                | "LC_CTYPE"
                | "LC_MESSAGES"
                | "TERM"
                | "COLORTERM"
                | "NO_COLOR"
                | "TZ"
                | "TMPDIR"
                | "TMP"
                | "TEMP"
                | "SYSTEMROOT"
                | "WINDIR"
                | "USERPROFILE"
                | "PATHEXT"
                | "COMSPEC"
        ) {
            out.insert(key.clone(), value.clone());
        }
    }
    out
}
/// Clear inherited variables first, including those missing from the snapshot.
pub fn apply_child_environment(
    command: &mut std::process::Command,
    source: &Variables,
    config: &Value,
) {
    command.env_clear().envs(child_environment(source, config));
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("BUZZ_MANAGED_AGENT", InputType::Text, None)]
};

pub fn prefix_terminal_first_party_env_prefixes(value: &str) -> bool {
    ["BUZZ_"].iter().any(|part| value.starts_with(part))
}

pub fn matches_op_vault_auth_env(value: &str) -> bool {
    matches!(value, "OP_CONNECT_HOST" | "OP_CONNECT_TOKEN" | "OP_SESSION")
}

crate::native::inputs::fields! {
    Metadata {
        category,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        source,
    }
    Model {
        api,
    }
    Node {
        mcp_servers,
        model,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        category,
    }
}

crate::native::inputs::required! {
    Model {
        api,
    }
}

crate::native::inputs::checks! {
    Meta {
        category_is_messaging ["category"] eq => "messaging",
    }
}
