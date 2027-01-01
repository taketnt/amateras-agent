//! Resolve local readiness without reading provider credentials or starting I/O.
use super::{
    scheduler_delivery::{delivery_lane_value, Routes},
    scheduler_prompt::job_skill_names,
};
use serde_json::Value;
use std::{collections::BTreeSet, io::ErrorKind};

pub const BLOCKED_CONFIG_MARKER: &str = "[blocked_config]";
pub const BLOCKED_CONFIG_SILENT_MARKER: &str = "[blocked_config:silent]";

pub fn cron_preflight_enabled(cfg: &Value) -> bool {
    cfg["cron"]["preflight"] != false
}
pub fn cron_default_provider(cfg: &Value) -> &str {
    cfg["cron"]["model_provider"]
        .as_str()
        .unwrap_or_default()
        .trim()
}

pub fn is_transient_provider_resolve_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::TimedOut
            | ErrorKind::WouldBlock
    ) || [
        "nodename nor servname",
        "name or service not known",
        "temporary failure in name resolution",
        "network is unreachable",
    ]
    .iter()
    .any(|&s| error.to_string().to_ascii_lowercase().contains(s))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tools {
    NotConfigured,
    Ready,
    Reconnecting,
    Empty,
}
pub trait Readiness {
    /// Check only the project's configured provider allowlist and local setup.
    fn provider(&self, name: &str, job: &Value) -> Result<(), String>;
    fn skill(&self, name: &str) -> Option<Value>;
    fn tools(&self, name: &str) -> Tools;
}

pub fn preflight_check_skills(job: &Value, host: &dyn Readiness) -> Result<(), String> {
    for name in job_skill_names(job) {
        let Some(data) = host.skill(&name) else {
            continue;
        };
        if data["success"] != true
            || (data["setup_needed"] != true && data["readiness_status"] != "setup_needed")
        {
            continue;
        }
        let mut missing = vec![];
        for (field, label) in [
            ("missing_required_environment_variables", "env"),
            ("missing_required_commands", "command"),
            ("missing_credential_files", "credential file"),
        ] {
            for item in data[field]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                missing.push(format!("{label} {item}"));
            }
        }
        if missing.is_empty() {
            missing.push("required setup incomplete".to_owned());
        }
        return Err(format!(
            "attached skill '{name}' is not ready: missing {}",
            missing.join(", ")
        ));
    }
    Ok(())
}

pub fn empty_requested_mcp_toolsets(job: &Value, host: &dyn Readiness) -> Vec<String> {
    job["enabled_toolsets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| host.tools(name) == Tools::Empty)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn preflight_job_config(
    job: &Value,
    cfg: &Value,
    routes: &Routes<'_>,
    host: &dyn Readiness,
) -> Result<(), String> {
    if !cron_preflight_enabled(cfg) {
        return Ok(());
    }
    if job["no_agent"] != true {
        let provider = job["provider"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| cron_default_provider(cfg));
        host.provider(provider, job)?;
        preflight_check_skills(job, host)?;
    }
    let primary = routes.resolve_delivery_targets(job, false);
    if let Some(reason) = primary.skipped.first() {
        return Err(reason.clone());
    }
    let lane = delivery_lane_value(job, false);
    if primary.targets.is_empty() && !matches!(lane.as_str(), "local" | "origin" | "all") {
        return Err(format!("no delivery target resolved for {lane}"));
    }
    Ok(())
}

crate::hermes_cli::config::readers! {
    CronCfg {
        preflight => true,
    }
    Cfg {
        cron,
    }
}

pub fn matches_chat_scoped_thread_platforms(value: &str) -> bool {
    matches!(value, "telegram" | "slack" | "matrix" | "mattermost")
}

pub fn matches_transient_net_exc_names(value: &str) -> bool {
    matches!(
        value,
        "ConnectError"
            | "ConnectTimeout"
            | "ReadTimeout"
            | "WriteTimeout"
            | "PoolTimeout"
            | "NetworkError"
            | "TimeoutException"
            | "ClientConnectorError"
            | "ClientConnectorDNSError"
            | "ServerTimeoutError"
            | "ClientOSError"
    )
}

crate::native::inputs::fields! {
    Payload {
        readiness_status,
        setup_needed,
        success,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        base_url,
        deliver => "local",
        enabled_toolsets || [],
        id,
        model,
        provider,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Target {
        chat_id || "",
        thread_id,
    }
}

crate::native::inputs::required! {
    Job {
        base_url,
    }
    Layered {
        gateway,
    }
    Matched {
        chat_id,
    }
    Target {
        platform,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Payload {
        setup_needed_or_readiness_status ["setup_needed", "readiness_status"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        cron,
    }
    Cron {
        model_provider || "",
    }
    CronCfg {
        preflight => true,
    }
    Layered {
        gateway,
        profile_routes,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_explicit_base_url ["explicit_base_url"],
    }
}

crate::native::inputs::checks! {
    Job {
        has_base_url ["base_url"] truthy,
    }
    Payload {
        has_setup_needed ["setup_needed"] truthy,
        readiness_status_is_setup_needed ["readiness_status"] eq => "setup_needed",
    }
}

crate::native::inputs::normalized! {
    Cron {
        model_provider_strip ["model_provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Probe;
    impl Readiness for Probe {
        fn provider(&self, _: &str, _: &Value) -> Result<(), String> {
            Ok(())
        }
        fn skill(&self, _: &str) -> Option<Value> {
            None
        }
        fn tools(&self, name: &str) -> Tools {
            if name == "warming" {
                Tools::Reconnecting
            } else {
                Tools::Empty
            }
        }
    }
    #[test]
    fn reconnecting_is_not_permanent_failure() {
        let j = json!({"enabled_toolsets":["warming","empty"]});
        assert_eq!(empty_requested_mcp_toolsets(&j, &Probe), ["empty"]);
        assert!(cron_preflight_enabled(&json!({})));
    }
}
