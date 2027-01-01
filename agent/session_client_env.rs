//! Per-session client settings. No reads or writes to the process environment.
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const CONFIG_KEY: &str = "client_env_passthrough";
pub const BEHAVIOUR_ENV: [&str; 4] = [
    "AMATERAS_EPHEMERAL_SYSTEM_PROMPT",
    "AMATERAS_PREFILL_MESSAGES_FILE",
    "AMATERAS_INFERENCE_PROVIDER",
    "AMATERAS_ENABLE_PROJECT_PLUGINS",
];
pub const HOST_BEHAVIOUR: [&str; 2] = [
    "AMATERAS_PREFILL_MESSAGES_FILE",
    "AMATERAS_ENABLE_PROJECT_PLUGINS",
];
pub const TOOL_ENV: [&str; 7] = [
    "PATH",
    "VIRTUAL_ENV",
    "GOPATH",
    "GOROOT",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "JAVA_HOME",
];
pub const TOOL_ENV_PREFIXES: [&str; 4] = ["CONDA_", "NODE_", "NVM_", "PYENV_"];
const SECRET: [&str; 13] = [
    "KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "CREDENTIAL",
    "PASSWD",
    "AUTH",
    "DSN",
    "WEBHOOK",
    "CREDS",
    "BEARER",
    "APIKEY",
    "COOKIE",
];
pub fn configured_names(config: &Value) -> BTreeSet<&str> {
    config["terminal"][CONFIG_KEY]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}
pub fn client_env_rules(config: &Value, local: bool) -> Value {
    let mut names = BTreeSet::new();
    if local {
        names.extend(TOOL_ENV);
        names.extend(configured_names(config))
    }
    let behaviour: Vec<_> = BEHAVIOUR_ENV
        .into_iter()
        .filter(|s| local || !HOST_BEHAVIOUR.contains(s))
        .collect();
    json!({"behaviour":behaviour,"names":names,"prefixes":if local{TOOL_ENV_PREFIXES.to_vec()}else{vec![]},"secret":SECRET})
}
fn matches(rules: &Value, key: &str, test: impl Fn(&str) -> bool) -> bool {
    rules[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(test)
}
fn travels(name: &str, rules: &Value) -> bool {
    let upper = name.to_ascii_uppercase();
    !upper.starts_with("AMATERAS_")
        && !SECRET.iter().any(|s| upper.contains(*s))
        && !matches(rules, "secret", |s| upper.contains(s))
}
fn kept(name: &str, rules: &Value) -> bool {
    (BEHAVIOUR_ENV.contains(&name) && matches(rules, "behaviour", |s| s == name))
        || (travels(name, rules)
            && (matches(rules, "names", |s| s == name)
                || matches(rules, "prefixes", |s| name.starts_with(s))))
}
pub fn collect_client_env(environ: &Value, config: &Value) -> Value {
    let rules = client_env_rules(config, true);
    Value::Object(
        environ
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| v.is_string() && kept(k, &rules))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}
pub fn normalise_client_env(value: &Value, rules: Option<&Value>) -> Result<Value, &'static str> {
    let mut left = 256 * 1024usize;
    let mut out = serde_json::Map::new();
    let env = value
        .as_object()
        .filter(|v| v.len() <= 256)
        .ok_or("invalid client_env")?;
    for (key, v) in env {
        let s = v.as_str().ok_or("invalid client variable")?;
        if key.is_empty() || key.contains('=') || key.contains('\0') || s.contains('\0') {
            return Err("invalid client variable");
        }
        left = left
            .checked_sub(key.len() + s.len())
            .ok_or("client_env too large")?;
        if rules.is_none_or(|r| kept(key, r)) {
            out.insert(key.clone(), v.clone());
        }
    }
    Ok(Value::Object(out))
}
pub fn accept_client_env(
    value: &Value,
    config: &Value,
    local: bool,
) -> Result<Value, &'static str> {
    normalise_client_env(value, Some(&client_env_rules(config, local)))
}
pub fn retry_matches(committed: &Value, request: &Value) -> bool {
    let stored = &committed["client_env_json"];
    let Some(sent) = request.get("client_env") else {
        return stored.is_null();
    };
    let Some(expected) = stored
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return false;
    };
    let rules = match &committed["client_env_rules_json"] {
        Value::Null => None,
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(r) if r.is_object() => Some(r),
            _ => return false,
        },
        _ => return false,
    };
    normalise_client_env(sent, rules.as_ref()).is_ok_and(|v| v == expected)
}
pub struct ClientEnvScope {
    env: Value,
    local: bool,
    rules: Value,
}
impl ClientEnvScope {
    pub fn bind(raw: &Value, config: &Value, local: bool) -> Result<Self, &'static str> {
        let rules = client_env_rules(config, local);
        let env = normalise_client_env(raw, Some(&rules))?;
        Ok(Self { env, local, rules })
    }
    pub fn bound_client_env(&self) -> &Value {
        &self.env
    }
    pub fn session_env<'a>(&'a self, host: &'a Value, name: &str, default: &'a str) -> &'a str {
        let source = if !self.local && HOST_BEHAVIOUR.contains(&name) {
            host
        } else {
            &self.env
        };
        source[name].as_str().unwrap_or(default)
    }
    pub fn tool_env(&self) -> Value {
        let mut result = json!({});
        if self.local {
            for (k, v) in self.env.as_object().into_iter().flatten() {
                if travels(k, &self.rules) {
                    result[k.as_str()] = v.clone()
                }
            }
        }
        result
    }
    /// For local toolchain resolution only. The host base never travels to a client.
    pub fn toolchain_environ(&self, base: &Value) -> Value {
        let mut out = base.as_object().cloned().unwrap_or_default();
        for key in BEHAVIOUR_ENV {
            if self.local || !HOST_BEHAVIOUR.contains(&key) {
                out.remove(key);
            }
        }
        if self.local {
            out.retain(|k, _| {
                k == "PATH"
                    || !(matches(&self.rules, "names", |s| s == k.as_str())
                        && travels(k, &self.rules)
                        || matches(&self.rules, "prefixes", |s| k.starts_with(s)))
            });
            if let Value::Object(values) = self.tool_env() {
                out.extend(values)
            }
        }
        Value::Object(out)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        terminal,
    }
}

pub const MAX_NAMES: usize = 256;
pub const MAX_BYTES: usize = 256 * 1024;

crate::native::inputs::required! {
    Request {
        client_env,
    }
    Rules {
        behaviour,
        names,
        prefixes,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Request {
        client_env ["client_env"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Committed {
        client_env_json,
        client_env_rules_json,
    }
    Config {
        terminal,
    }
}
