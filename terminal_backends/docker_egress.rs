//! Check policy collisions. No proxy credentials or host environment are forwarded.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
pub const EGRESS_LABEL_KEY: &str = "amateras-egress";
const CONTROLS: &[&str] = &[
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "REQUESTS_CA_BUNDLE",
    "SSL_CERT_FILE",
    "CURL_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "NODE_OPTIONS",
];
pub fn critical_egress_env_names(names: &[String]) -> BTreeSet<String> {
    CONTROLS
        .iter()
        .map(|s| s.to_string())
        .chain(names.iter().map(|s| s.to_ascii_uppercase()))
        .collect()
}
pub fn egress_reuse_fingerprint(
    volumes: &[String],
    overrides: &BTreeMap<String, String>,
    hosts: &[String],
) -> String {
    if volumes.is_empty() && overrides.is_empty() && hosts.is_empty() {
        return "off".into();
    }
    let data = json!({"volume_args":volumes,"env_overrides":overrides,"host_args":hosts});
    format!("{:x}", Sha256::digest(data.to_string()))[..24].into()
}
fn env_flag(arg: &str) -> Option<(&str, Option<&str>)> {
    if arg.starts_with("--") {
        let (flag, v) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        return matches!(flag, "--env" | "--env-file").then_some((flag, v));
    }
    let rest = arg
        .strip_prefix('-')?
        .trim_start_matches(['d', 'i', 't', 'P', 'q'])
        .strip_prefix('e')?;
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    Some(("--env", (!rest.is_empty()).then_some(rest)))
}
pub fn extra_args_egress_collisions(
    args: &[String],
    critical: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if let Some((flag, inline)) = env_flag(arg) {
            let val = inline
                .or_else(|| args.next().map(String::as_str))
                .unwrap_or("");
            let name = val.split('=').next().unwrap_or("").to_ascii_uppercase();
            if flag == "--env-file" || name.is_empty() {
                out.insert(flag.into());
            } else if critical.contains(&name) {
                out.insert(name);
            }
        } else if let Some(flag @ ("--network" | "--net")) = arg.split('=').next() {
            out.insert(flag.into());
        }
    }
    out
}
pub fn check_forward_env_collisions(
    names: &[String],
    critical: &BTreeSet<String>,
) -> Result<(), &'static str> {
    if names
        .iter()
        .any(|n| critical.contains(&n.to_ascii_uppercase()))
    {
        return Err("Protected egress variable");
    }
    if !names.is_empty() {
        return Err("Host environment forwarding disabled");
    }
    Ok(())
}
pub fn check_docker_env_collisions(
    env: &BTreeMap<String, String>,
    critical: &BTreeSet<String>,
) -> Result<(), &'static str> {
    if env.keys().any(|k| {
        critical.contains(&k.to_ascii_uppercase()) || super::local_env_policy::is_always_strip(k)
    }) {
        return Err("Protected Docker environment override");
    }
    Ok(())
}
pub fn check_extra_args_collisions(
    args: &[String],
    critical: &BTreeSet<String>,
) -> Result<(), &'static str> {
    if extra_args_egress_collisions(args, critical).is_empty() {
        Ok(())
    } else {
        Err("Docker egress policy override")
    }
}

crate::hermes_cli::config::readers! {
    ProxyCfg {
        enabled,
        enforce_on_docker => true,
    }
}

pub const ORDERED_CA_MODE_FLAGS: &[&str] = &["--use-openssl-ca", "--use-bundled-ca"];

crate::native::inputs::required! {
    Merged {
        node_options ["NODE_OPTIONS"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Merged {
        node_options ["NODE_OPTIONS"] => "",
    }
    ProxyCfg {
        enabled,
        enforce_on_docker => true,
    }
}

crate::native::inputs::edits! {
    Merged {
        pop_node_options remove ["NODE_OPTIONS"] => null,
    }
}

crate::native::inputs::assign! {
    Merged {
        set_node_options ["NODE_OPTIONS"],
    }
}

crate::native::inputs::checks! {
    ProxyCfg {
        has_enabled ["enabled"] truthy,
    }
}
