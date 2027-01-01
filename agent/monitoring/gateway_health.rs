use super::{
    events::{Kind, MonitoringEvent},
    redaction::{safe_instance_id, version},
};
use crate::gateway::status_report::payload::allowlisted_status;
use serde_json::{json, Value};
#[derive(Clone, Debug)]
pub struct GatewayMetric {
    pub name: &'static str,
    pub value: f64,
    pub attributes: Value,
}
#[derive(Default)]
pub struct GatewayHealthSnapshot {
    pub metrics: Vec<GatewayMetric>,
    pub events: Vec<MonitoringEvent>,
}
impl GatewayHealthSnapshot {
    pub(super) fn add(&mut self, name: &'static str, value: f64, attributes: &Value) {
        if value.is_finite() {
            self.metrics.push(GatewayMetric {
                name,
                value,
                attributes: attributes.clone(),
            });
        }
    }
}
pub fn classify_gateway_error(raw: &str) -> &'static str {
    let s = raw.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(*w));
    if has(&["auth", "token", "unauthorized", "forbidden", "401", "403"]) {
        "auth_failed"
    } else if s.contains("rate") && s.contains("limit") {
        "rate_limited"
    } else if has(&["timeout", "timed out"]) {
        "timeout"
    } else if has(&[
        "network",
        "connection",
        "dns",
        "socket",
        "connect call failed",
        "failed to connect",
        "cannot connect",
        "unreachable",
        "name resolution",
    ]) {
        "network_error"
    } else if has(&["config", "missing", "invalid"]) {
        "invalid_config"
    } else if s.contains("startup") {
        "startup_failed"
    } else if s.contains("fatal") {
        "platform_fatal"
    } else {
        "unknown"
    }
}
pub fn classify_exit_reason(raw: &Value, state: &str, restart: bool) -> Option<&'static str> {
    if restart {
        return Some("restart_requested");
    }
    let s = raw.as_str().unwrap_or_default().to_ascii_lowercase();
    let class = classify_gateway_error(&s);
    if state.eq_ignore_ascii_case("startup_failed") {
        return Some(if class == "unknown" {
            "startup_failed"
        } else {
            class
        });
    }
    if raw.is_null() {
        return None;
    }
    if ["signal", "sigterm", "sigint"]
        .iter()
        .any(|word| s.contains(*word))
    {
        return Some("signal");
    }
    if state.eq_ignore_ascii_case("stopped") && (s.contains("shutdown") || s.contains("stop")) {
        return Some("planned_stop");
    }
    Some(class)
}
pub fn source_logger_for_export(name: &str) -> Option<&str> {
    let mut parts = name.split('.');
    (name.len() <= 128
        && parts.next() == Some("gateway")
        && parts.all(|part| {
            !part.is_empty()
                && !part.as_bytes()[0].is_ascii_digit()
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }))
    .then_some(name)
}
pub fn subsystem_for_logger(name: &str) -> String {
    let mut parts = name.split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("gateway"), Some("relay"), _) => "platform.relay".into(),
        (Some("gateway"), Some("platforms"), Some(s)) if crate::gateway::config::messaging(s) => {
            format!("platform.{s}")
        }
        (Some("gateway"), Some("platforms"), _) => "platform".into(),
        _ => "gateway".into(),
    }
}
pub fn platform_for_subsystem(s: &str) -> Option<&str> {
    s.strip_prefix("platform.").filter(|s| !s.is_empty())
}
fn active(runtime: &Value) -> u64 {
    let v = &runtime["active_agents"];
    v.as_u64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .or_else(|| v.as_f64().map(|n| n as u64))
        .unwrap_or(0)
}
fn up(s: &str) -> bool {
    matches!(s, "running" | "connected" | "ok" | "ready")
}
fn fatal(s: &str) -> bool {
    matches!(s, "fatal" | "degraded" | "error" | "failed")
}
fn state(raw: &Value, platform: bool) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    let s = raw.as_str().unwrap_or_default().to_ascii_lowercase();
    let known = if platform {
        matches!(
            s.as_str(),
            "connecting" | "disconnected" | "disabled" | "paused" | "retrying"
        )
    } else {
        matches!(
            s.as_str(),
            "starting" | "draining" | "stopping" | "stopped" | "startup_failed"
        )
    };
    Some(if known || up(&s) || fatal(&s) {
        s
    } else {
        "unknown".into()
    })
}
fn platform_name(key: &str) -> &str {
    let name = key.split_once(':').map_or(key, |(_, s)| s);
    if crate::gateway::platform_registry::SUPPORTED.contains(&name) || name == "relay" {
        name
    } else {
        "unknown"
    }
}
fn error(v: &Value) -> &'static str {
    classify_gateway_error(
        v["error_code"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| v["error_message"].as_str())
            .unwrap_or(""),
    )
}
fn diagnostic(
    name: &str,
    platform: &str,
    class: &str,
    severity: &str,
    version: &str,
    old: Option<&str>,
    new: Option<&str>,
) -> MonitoringEvent {
    MonitoringEvent::new(
        Kind::GatewayDiagnostic,
        json!({"name":name,"subsystem":format!("platform.{platform}"),
        "platform":platform,"error_code":class,"error_class":class,"severity":severity,"version":version,
        "old_state":old,"new_state":new}),
    )
}
pub fn build_gateway_health_snapshot(
    runtime: &Value,
    running: bool,
    install_id: &str,
    release: &str,
    supervision: &str,
) -> GatewayHealthSnapshot {
    let mut out = GatewayHealthSnapshot::default();
    let release = version(release);
    let label = state(&runtime["gateway_state"], false).unwrap_or_else(|| "unknown".into());
    let agents = active(runtime);
    let drainable = running && matches!(label.as_str(), "running" | "degraded");
    let busy = drainable && agents > 0;
    let mode = supervision.to_ascii_lowercase();
    let mode = match mode.as_str() {
        "systemd" | "s6" | "container" | "launchd" | "manual" => mode.as_str(),
        _ => "unknown",
    };
    let base = json!({"service.instance.id":safe_instance_id(install_id),"service.version":release,"amateras.supervision_mode":mode});
    for (name, value) in [
        ("amateras.gateway.up", u64::from(running)),
        ("amateras.gateway.active_agents", agents),
        ("amateras.gateway.busy", u64::from(busy)),
        ("amateras.gateway.drainable", u64::from(drainable)),
        (
            "amateras.gateway.restart_requested",
            u64::from(runtime["restart_requested"] == true),
        ),
    ] {
        out.add(name, value as f64, &base);
    }
    let mut attrs = base.clone();
    attrs["amateras.gateway.state"] = json!(label);
    out.add("amateras.gateway.state", 1.0, &attrs);
    let public = allowlisted_status(&json!({"gateway_platforms":runtime["platforms"]}));
    let mut count = 0;
    let mut degraded = 0;
    for key in public["gateway_platforms"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
    {
        let entry = &runtime["platforms"][key];
        let platform = platform_name(key);
        let status = state(&entry["state"], true).unwrap_or_else(|| "unknown".into());
        let class = error(entry);
        let mut attr = base.clone();
        attr["amateras.platform"] = json!(platform);
        attr["amateras.platform.state"] = json!(status);
        out.add("amateras.platform.up", u8::from(up(&status)) as f64, &attr);
        attr["amateras.error_code"] = json!(class);
        out.add(
            "amateras.platform.degraded",
            u8::from(fatal(&status)) as f64,
            &attr,
        );
        count += 1;
        if fatal(&status) {
            degraded += 1;
            out.events.push(diagnostic(
                "platform.fatal",
                platform,
                class,
                if status == "fatal" {
                    "error"
                } else {
                    "warning"
                },
                release,
                None,
                None,
            ));
        }
    }
    out.events.insert(0,MonitoringEvent::new(Kind::GatewayHealth,json!({"name":"gateway.health_snapshot","gateway_state":label,
        "active_agents":agents,"gateway_busy":busy,"gateway_drainable":drainable,"platform_count":count,
        "fatal_platform_count":degraded,"version":release,"supervision_mode":mode})));
    out
}
pub fn runtime_status_transition(
    previous: &Value,
    current: &Value,
    release: &str,
) -> Vec<MonitoringEvent> {
    let mut events = vec![];
    let release = version(release);
    let old = state(&previous["gateway_state"], false);
    if let Some(new) = state(&current["gateway_state"], false).filter(|s| Some(s) != old.as_ref()) {
        let restart = current["restart_requested"] == true;
        let exit = classify_exit_reason(&current["exit_reason"], &new, restart);
        let health = |name: &str| {
            MonitoringEvent::new(
                Kind::GatewayHealth,
                json!({"name":name,
            "gateway_state":new,"old_state":old,"new_state":new,"restart_requested":restart,"exit_reason":exit,
            "active_agents":active(current),"version":release}),
            )
        };
        events.push(health("gateway.lifecycle"));
        if new == "stopped" {
            events.push(health("gateway.exit"));
        }
        if new == "startup_failed" {
            let class = classify_gateway_error(
                current["exit_reason"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("startup_failed"),
            );
            events.push(MonitoringEvent::new(Kind::GatewayDiagnostic,json!({"name":"gateway.startup_failed",
                "error_code":class,"error_class":class,"subsystem":"gateway","version":release,"severity":"error"})));
        }
    }
    for (k, row) in current["platforms"].as_object().into_iter().flatten() {
        let old = state(&previous["platforms"][k]["state"], true);
        let Some(new) = state(&row["state"], true).filter(|s| Some(s) != old.as_ref()) else {
            continue;
        };
        let severity = if matches!(new.as_str(), "fatal" | "failed" | "error") {
            "error"
        } else {
            "warning"
        };
        let name = platform_name(k);
        events.push(diagnostic(
            "platform.state_change",
            name,
            error(row),
            severity,
            release,
            old.as_deref(),
            Some(&new),
        ));
        if fatal(&new) {
            events.push(diagnostic(
                "platform.fatal",
                name,
                error(row),
                severity,
                release,
                None,
                None,
            ));
        }
    }
    events
}
pub fn diagnostic_log(
    logger: &str,
    severity: &str,
    text: &str,
    release: &str,
) -> Option<MonitoringEvent> {
    let logger = source_logger_for_export(logger)?;
    let severity = severity.to_ascii_lowercase();
    if !matches!(severity.as_str(), "warning" | "error" | "critical") {
        return None;
    }
    let subsystem = subsystem_for_logger(logger);
    let class = classify_gateway_error(text);
    Some(MonitoringEvent::new(
        Kind::GatewayDiagnostic,
        json!({"name":format!("gateway.log.{severity}"),
        "platform":platform_for_subsystem(&subsystem),"subsystem":subsystem,"severity":severity,
        "version":version(release),"error_class":class,"error_code":class}),
    ))
}

crate::native::patterns::compiled!(
    SOURCE_LOGGER_PATTERN,
    r#"\A(?:^gateway(?:\.[A-Za-z_][A-Za-z0-9_]*)*$)\z"#
);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        active_agents => 0,
        gateway_state,
        pid,
        restart_requested,
    }
    Runtime {
        active_agents => 0,
        gateway_state,
        pid,
        restart_requested,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Text {
        sigint ["sigint"],
        signal ["signal"],
        sigterm ["sigterm"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Pdata {
        error_code_or_error_message ["error_code", "error_message"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pdata {
        error_code,
        error_message,
        state,
    }
    Prev {
        state,
    }
}

crate::native::inputs::checks! {
    Current {
        has_restart_requested ["restart_requested"] truthy,
    }
}
