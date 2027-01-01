//! Typed, process-local terminal settings. Credential carriers stay outside the bridge.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Env = BTreeMap<String, String>;
pub const KEYS: &[&str] = &[
    "backend",
    "degraded_mode",
    "cwd",
    "temp_dir",
    "timeout",
    "lifetime_seconds",
    "docker_image",
    "ssh_host",
    "ssh_user",
    "ssh_port",
    "ssh_sync_files",
    "container_cpu",
    "container_memory",
    "container_disk",
    "container_persistent",
    "docker_volumes",
    "docker_mount_cwd_to_workspace",
    "docker_network",
    "docker_shm_size",
    "docker_run_as_host_user",
    "docker_snap_compat",
    "docker_persist_across_processes",
    "docker_shared_container_key",
    "docker_orphan_reaper",
    "sandbox_dir",
    "persistent_shell",
    "home_mode",
];

#[derive(Debug, Default)]
pub struct ResolvedTerminalEnv {
    pub values: Env,
    pub sources: BTreeMap<String, &'static str>,
    pub backend: String,
    pub docker_image_pinned: bool,
}

fn carrier(key: &str) -> String {
    if key == "backend" {
        "TERMINAL_ENV".into()
    } else {
        format!("TERMINAL_{}", key.to_ascii_uppercase())
    }
}

pub fn terminal_config_env_var_for_key(key: &str) -> Option<String> {
    let k = key.strip_prefix("terminal.")?;
    KEYS.contains(&k).then(|| carrier(k))
}

pub fn terminal_env_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        _ => v.to_string(),
    }
}

pub fn terminal_config_value_is_bridgeable(k: &str, v: &Value) -> bool {
    !(v.is_null()
        || (k == "cwd" && matches!(v.as_str().map(str::trim), Some("." | "auto" | "cwd"))))
}

pub fn normalize_terminal_mapping(input: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for &key in KEYS {
        if let Some(v) = input.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    if !out.contains_key("backend") && !input["env_type"].is_null() {
        out.insert("backend".into(), input["env_type"].clone());
    }
    Value::Object(out)
}

pub fn terminal_config_owned_env_vars(input: &Value) -> BTreeSet<String> {
    let raw = normalize_terminal_mapping(input);
    KEYS.iter()
        .copied()
        .filter(|&k| terminal_config_value_is_bridgeable(k, &raw[k]))
        .map(carrier)
        .collect()
}

pub fn is_ssh_remote_tilde_cwd(backend: &str, cwd: &str) -> bool {
    backend.trim().eq_ignore_ascii_case("ssh") && (cwd == "~" || cwd.starts_with("~/"))
}

pub fn resolve_terminal_env(
    raw: &Value,
    defaults: &Value,
    env: &Env,
    override_env: bool,
) -> ResolvedTerminalEnv {
    let raw = normalize_terminal_mapping(raw);
    let defaults = normalize_terminal_mapping(defaults);
    let mut out = ResolvedTerminalEnv::default();
    for &key in KEYS {
        let var = carrier(key);
        let present = terminal_config_value_is_bridgeable(key, &raw[key]);
        let (mut s, source) = if override_env && present {
            (terminal_env_value(&raw[key]), "config")
        } else if let Some(v) = env.get(&var) {
            (v.clone(), "env")
        } else if present {
            (terminal_env_value(&raw[key]), "default")
        } else if terminal_config_value_is_bridgeable(key, &defaults[key]) {
            (terminal_env_value(&defaults[key]), "default")
        } else {
            continue;
        };
        if key == "backend" {
            out.backend.clone_from(&s);
        }
        if key == "cwd"
            && source != "env"
            && (out.backend.is_empty() || out.backend.trim().eq_ignore_ascii_case("local"))
        {
            if let Some(home) = env.get("HOME").or_else(|| env.get("USERPROFILE")) {
                if s == "~" || s.starts_with("~/") {
                    s = format!("{}{}", home.trim_end_matches('/'), &s[1..]);
                }
            }
        }
        out.values.insert(var.clone(), s);
        out.sources.insert(var, source);
    }
    out.docker_image_pinned = out.sources.get("TERMINAL_DOCKER_IMAGE") == Some(&"config")
        || env
            .get("TERMINAL_DOCKER_IMAGE_PINNED")
            .map_or_else(|| env.contains_key("TERMINAL_DOCKER_IMAGE"), |s| s == "1");
    out
}

pub fn apply_terminal_env(
    target: &mut Env,
    raw: &Value,
    defaults: &Value,
    override_env: bool,
) -> ResolvedTerminalEnv {
    let out = resolve_terminal_env(raw, defaults, target, override_env);
    target.insert(
        "TERMINAL_DOCKER_IMAGE_PINNED".into(),
        u8::from(out.docker_image_pinned).to_string(),
    );
    target.extend(out.values.clone());
    out
}

crate::native::inputs::required! {
    EnvIn {
        terminal_docker_image_pinned ["TERMINAL_DOCKER_IMAGE_PINNED"],
    }
    Mapping {
        env_type,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    EnvIn {
        terminal_docker_image ["TERMINAL_DOCKER_IMAGE"],
        terminal_docker_image_pinned ["TERMINAL_DOCKER_IMAGE_PINNED"],
    }
    Mapping {
        env_type ["env_type"],
    }
    Normalized {
        backend ["backend"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Sources {
        terminal_docker_image ["TERMINAL_DOCKER_IMAGE"],
    }
}

crate::native::inputs::assign! {
    Normalized {
        set_backend ["backend"],
    }
    Target {
        set_terminal_docker_image_pinned ["TERMINAL_DOCKER_IMAGE_PINNED"],
    }
}

crate::native::inputs::checks! {
    Sources {
        terminal_docker_image_is_config ["TERMINAL_DOCKER_IMAGE"] eq => "config",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_false_remote_home_and_fallbacks() {
        let mut env = Env::from([
            ("HOME".into(), "/local".into()),
            ("TERMINAL_ENV".into(), "".into()),
        ]);
        let cfg = json!({"env_type":"ssh","cwd":"~/p","container_persistent":false,"docker_image":"","docker_env":{"X":"secret"}});
        let r = resolve_terminal_env(&cfg, &Value::Null, &env, false);
        assert_eq!(r.values["TERMINAL_CWD"], "/local/p");
        assert!(!r.docker_image_pinned);
        let r = apply_terminal_env(&mut env, &cfg, &Value::Null, true);
        assert!(r.docker_image_pinned);
        assert_eq!(env["TERMINAL_CWD"], "~/p");
        assert_eq!(env["TERMINAL_CONTAINER_PERSISTENT"], "False");
        assert!(!env.contains_key("TERMINAL_DOCKER_ENV"));
        assert!(terminal_config_owned_env_vars(&json!({"cwd":"auto"})).is_empty());
    }
}
