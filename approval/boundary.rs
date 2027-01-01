//! Describe the execution boundary for an approval card. Facts are not grants.
use serde_json::{json, Value};
use std::collections::HashMap;
fn mount_target(flag: &str, v: &str) -> Option<String> {
    let (target, ro) = if flag == "--mount" {
        let mut fields = HashMap::new();
        for field in v.split(',') {
            let (k, val) = field.split_once('=').unwrap_or((field, ""));
            if fields.insert(k, val).is_some() {
                return None;
            }
        }
        if fields.get("type") == Some(&"tmpfs") {
            return Some(String::new());
        }
        let target = *fields
            .get("target")
            .or_else(|| fields.get("dst"))
            .or_else(|| fields.get("destination"))?;
        let ro = ["readonly", "ro"]
            .iter()
            .any(|k| matches!(fields.get(*k).copied(), Some("" | "1" | "true")));
        (target, ro)
    } else {
        let parts = v.split(':').collect::<Vec<_>>();
        match parts.as_slice() {
            [src, dst] if !src.is_empty() => (*dst, false),
            [src, dst, mode] if !src.is_empty() => (*dst, mode.split(',').any(|m| m == "ro")),
            _ => return None,
        }
    };
    if !target.starts_with('/') || target.chars().any(char::is_control) {
        return None;
    }
    Some(format!("{target}{}", if ro { " (read-only)" } else { "" }))
}
fn docker(config: &Value, automatic: &[String]) -> (Value, Value) {
    let mut known = config.is_object();
    let mut paths = Vec::new();
    let mut network = Some("on");
    if let Some(raw) = config.get("docker_volumes") {
        if !raw.is_array() {
            known = false
        }
        for spec in raw.as_array().into_iter().flatten() {
            if let Some(dst) = spec.as_str().and_then(|v| mount_target("-v", v)) {
                paths.push(dst)
            } else {
                known = false
            }
        }
    }
    let mut extra = vec![];
    if let Some(raw) = config.get("docker_extra_args") {
        if !raw.is_array() {
            known = false;
            network = None;
        }
        for arg in raw.as_array().into_iter().flatten() {
            if let Some(v) = arg.as_str() {
                extra.push(v)
            } else {
                known = false;
                network = None
            }
        }
    }
    let mut args = extra.into_iter();
    while let Some(arg) = args.next() {
        let (flag, value) = if arg.starts_with("-v") && arg.len() > 2 && !arg.starts_with("-v=") {
            ("-v", Some(&arg[2..]))
        } else if let Some((f, v)) = arg.split_once('=') {
            (f, Some(v))
        } else {
            (arg, None)
        };
        match flag {
            "--privileged" | "--volumes-from" | "--device" | "--pid" => known = false,
            "--mount" | "--volume" | "-v" => match value
                .or_else(|| args.next())
                .and_then(|v| mount_target(flag, v))
            {
                Some(v) if !v.is_empty() => paths.push(v),
                Some(_) => {}
                None => known = false,
            },
            "--net" | "--network" => {
                network = match value.or_else(|| args.next()) {
                    Some("none") => Some("off"),
                    Some("host") => Some("unrestricted"),
                    Some(n) if !n.is_empty() && !n.contains(':') => Some("on"),
                    _ => None,
                }
            }
            _ => {}
        }
    }
    let mut defaults = Vec::new();
    if config["docker_mount_cwd_to_workspace"] == true {
        if paths
            .iter()
            .any(|p| p.split_whitespace().next() == Some("/workspace"))
        {
            known = false
        } else {
            defaults.push("/workspace".to_owned())
        }
    }
    defaults.extend(paths);
    if config["container_persistent"].as_bool().unwrap_or(true) {
        for p in ["/root", "/workspace"] {
            if !defaults
                .iter()
                .any(|v| v.trim_end_matches(" (read-only)").trim_end_matches('/') == p)
                && !automatic.iter().any(|v| v == p)
            {
                defaults.push(p.into());
            }
        }
    }
    defaults.extend(automatic.iter().map(|v| format!("{v} (read-only)")));
    if config["docker_network"] == false {
        network = Some("off")
    } else if config
        .get("docker_network")
        .is_some_and(|v| !v.is_boolean())
    {
        network = None
    }
    let mounts = if known {
        json!({"scope":"listed","source":"configured","paths":defaults})
    } else {
        json!({"scope":"unknown","source":"unknown"})
    };
    let net = match network {
        Some(n) => json!({"policy":n,"source":"configured"}),
        None => json!({"policy":"unknown","source":"unknown"}),
    };
    (mounts, net)
}
pub fn boundary_facts(
    env: &str,
    config: Option<&Value>,
    host_access: bool,
    live: Option<&str>,
) -> Value {
    card_boundary(env, config, host_access, live, &[])
}
pub fn card_boundary(
    env: &str,
    config: Option<&Value>,
    host_access: bool,
    live: Option<&str>,
    automatic_readonly: &[String],
) -> Value {
    let mut mounts = json!({"source":"unknown","scope":"unknown"});
    let mut network = json!({"source":"unknown","policy":"unknown"});
    let default = match env {
        "" | "local" | "device" => {
            mounts = json!({"scope":if env=="device"{"device"}else{"host"},"source":"configured"});
            network = json!({"policy":"unrestricted","source":"configured"});
            if env == "device" {
                "unknown"
            } else {
                "verified"
            }
        }
        "docker" => {
            if let Some(c) = config.filter(|v| v.is_object()) {
                (mounts, network) = docker(c, automatic_readonly);
            }
            if host_access {
                mounts["host_access"] = json!(true);
            }
            "configured"
        }
        "ssh" => {
            mounts = json!({"scope":"host","source":"configured"});
            "configured"
        }
        _ => "unknown",
    };
    let availability = match live {
        Some(s @ ("verified" | "configured" | "unavailable" | "unknown")) => s,
        Some(_) => "unknown",
        None => default,
    };
    json!({"host":if env=="device"{"device"}else{"tool_host"},"availability":availability,"mounts":mounts,"network":network})
}

crate::hermes_cli::config::readers! {
    Config {
        docker_extra_args,
        docker_volumes,
        container_persistent => true,
        docker_mount_cwd_to_workspace,
        docker_network => true,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ExtraArgs {
        mounts: Vec<String> => [],
        mounts_known: bool => true,
        network: Option<String> => null,
        network_known: bool => true,
    }
}

pub fn matches_remote_sandbox(value: &str) -> bool {
    matches!(
        value,
        "modal" | "managed_modal" | "daytona" | "vercel_sandbox"
    )
}

pub fn lookup_network_policy(key: &str) -> Option<&'static str> {
    match key {
        "none" => Some("off"),
        "host" => Some("unrestricted"),
        "bridge" | "default" => Some("on"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        docker_extra_args || [],
    }
    Fields {
        destination,
        dst,
        target,
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Fields {
        target_or_dst_or_destination ["target", "dst", "destination"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        container_persistent => true,
        docker_mount_cwd_to_workspace,
        docker_network => true,
        docker_volumes,
    }
}

crate::native::inputs::assign! {
    Mounts {
        set_host_access ["host_access"] => true,
    }
}

crate::native::inputs::checks! {
    Config {
        has_docker_mount_cwd_to_workspace ["docker_mount_cwd_to_workspace"] truthy,
    }
    Fields {
        type_is_tmpfs ["type"] eq => "tmpfs",
    }
}
