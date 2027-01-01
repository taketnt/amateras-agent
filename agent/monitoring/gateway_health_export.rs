//! Local aggregation only. No runtime listener or external sink is installed.
use super::{
    cron_health::{build_cron_health_snapshot, CronProbes},
    emitter::MonitoringEmitter,
    gateway_health::{build_gateway_health_snapshot, GatewayHealthSnapshot},
    memory_health::build_memory_health_metrics,
    otlp_exporter::project_batch,
};
use serde_json::Value;

pub fn supervision_mode(env: &Value, container_marker: bool) -> &'static str {
    let has = |name: &str| env[name].as_str().is_some_and(|s| !s.is_empty());
    if has("INVOCATION_ID") {
        "systemd"
    } else if has("S6_CMD_ARG0") || has("S6_VERSION") {
        "s6"
    } else if container_marker || has("container") {
        "container"
    } else if has("LAUNCHD_SOCKET") {
        "launchd"
    } else {
        "manual"
    }
}
pub fn severity_number(level: &str) -> u8 {
    match level.to_ascii_lowercase().as_str() {
        "debug" => 5,
        "info" => 9,
        "error" => 17,
        "critical" | "fatal" => 21,
        _ => 13,
    }
}
pub struct SnapshotInputs<'a> {
    pub runtime: &'a Value,
    pub running: bool,
    pub install_id: &'a str,
    pub version: &'a str,
    pub supervision: &'a str,
    pub background_work: Option<u64>,
    pub background_delegations: Option<u64>,
    pub memory: Option<&'a Value>,
    pub cron: Option<CronProbes<'a>>,
}
pub fn read_runtime_snapshot(
    input: &SnapshotInputs<'_>,
    now: f64,
    events_only: bool,
) -> GatewayHealthSnapshot {
    let mut result = build_gateway_health_snapshot(
        input.runtime,
        input.running,
        input.install_id,
        input.version,
        input.supervision,
    );
    if events_only {
        result.metrics.clear();
        return result;
    }
    let base = result
        .metrics
        .first()
        .map(|m| m.attributes.clone())
        .unwrap_or_default();
    for (name, count) in [
        ("amateras.gateway.background_work", input.background_work),
        (
            "amateras.gateway.background_delegations",
            input.background_delegations,
        ),
    ] {
        if let Some(n) = count {
            result.add(name, n as f64, &base);
        }
    }
    if let Some(memory) = input.memory {
        result
            .metrics
            .extend(build_memory_health_metrics(&base, memory));
    }
    if let Some(cron) = &input.cron {
        let snapshot = build_cron_health_snapshot(cron, now);
        result.metrics.extend(snapshot.metrics);
        result.events.extend(snapshot.events);
    }
    result
}
pub fn emit_snapshot_events(snapshot: &GatewayHealthSnapshot, local: &MonitoringEmitter) {
    for event in &snapshot.events {
        local.emit(event.clone());
    }
}
pub fn public_events(snapshot: &GatewayHealthSnapshot) -> Vec<Value> {
    project_batch(&snapshot.events)
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("INVOCATION_ID", InputType::Text, None),
        Input::new("LAUNCHD_SOCKET", InputType::Text, None),
        Input::new("S6_CMD_ARG0", InputType::Text, None),
        Input::new("S6_VERSION", InputType::Text, None),
    ]
};

pub fn lookup_severity_names(key: &str) -> Option<&'static str> {
    match key {
        "critical" | "fatal" => Some("FATAL"),
        "error" => Some("ERROR"),
        "info" | "information" => Some("INFO"),
        "debug" => Some("DEBUG"),
        _ => None,
    }
}

crate::native::inputs::required! {
    Sdk {
        batch_log_record_processor ["BatchLogRecordProcessor"],
        invalid_span_id ["INVALID_SPAN_ID"],
        invalid_trace_id ["INVALID_TRACE_ID"],
        log_record ["LogRecord"],
        logger_provider ["LoggerProvider"],
        meter_provider ["MeterProvider"],
        observation ["Observation"],
        otlplog_exporter ["OTLPLogExporter"],
        otlpmetric_exporter ["OTLPMetricExporter"],
        periodic_exporting_metric_reader ["PeriodicExportingMetricReader"],
        resource ["Resource"],
        severity_number ["SeverityNumber"],
        trace_flags ["TraceFlags"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ev {
        event,
        source_logger,
        ts_ns,
    }
    Gh {
        diagnostic_events_enabled => true,
        logs_export_interval_seconds => 5,
        metrics_enabled => true,
        warning_error_events_enabled => true,
    }
    Otlp {
        endpoint,
    }
}

crate::native::inputs::checks! {
    Ev {
        event_is_not_gateway_diagnostic ["event"] ne => "gateway_diagnostic",
    }
}

crate::native::inputs::normalized! {
    Ev {
        severity_upper ["severity"] upper true true => "warning",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn degraded_still_serves_without_disclosing_runtime_identity() {
        let raw = json!({"gateway_state":"degraded","pid":123,"active_agents":"2","platforms":{
            "tenant:slack":{"state":"fatal","error_message":"token secret https://private.example/",
                "writer_pid":123},"line":{"state":"ok"}}});
        let snapshot = build_gateway_health_snapshot(&raw, true, "device-id", "1.2", "manual");
        let events = public_events(&snapshot);
        assert_eq!(events[0]["amateras.gateway_busy"], true);
        assert_eq!(events[0]["amateras.gateway_drainable"], true);
        assert_eq!(events[0]["amateras.fatal_platform_count"], 1);
        assert_eq!(events[1]["amateras.error_class"], "auth_failed");
        let text = json!(events).to_string();
        for secret in ["secret", "private.example", "tenant", "device-id", "pid"] {
            assert!(!text.contains(secret));
        }
    }
}
