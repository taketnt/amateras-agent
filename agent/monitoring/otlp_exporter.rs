//! Offline OTLP field projection only. No exporter, endpoint, headers or network client.
use super::{
    events::MonitoringEvent,
    redaction::{redact_for_export, safe_instance_id},
};
use serde_json::{json, Value};

pub fn safe_resource_attributes(raw: &Value) -> Value {
    let mut result = json!({});
    for key in [
        "service.name",
        "service.namespace",
        "service.version",
        "service.instance.id",
        "deployment.environment.name",
        "cloud.provider",
        "cloud.platform",
        "cloud.region",
        "telemetry.scope",
    ] {
        let Some(s) = raw[key].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if key == "service.instance.id" {
            result[key] = json!(safe_instance_id(s));
        } else if s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && redact_for_export(s) == s
        {
            result[key] = json!(s);
        }
    }
    result
}
pub fn runtime_resource_attributes(config: &Value, diagnostics: bool) -> Value {
    let mut attrs = safe_resource_attributes(
        &config["monitoring"]["gateway_health_export"]["resource_attributes"],
    );
    attrs["service.name"] = json!("amateras-gateway");
    attrs["service.instance.id"] = json!(safe_instance_id(
        config["monitoring"]["install_id"]
            .as_str()
            .unwrap_or_default()
    ));
    attrs["telemetry.scope"] = json!(if diagnostics {
        "gateway_diagnostics"
    } else {
        "gateway_health"
    });
    attrs
}
pub fn span_attrs(event: &MonitoringEvent) -> Value {
    let e = event.fields();
    let (kind,keys)=match e["event"].as_str(){
        Some("gateway_health")=>("gateway_health","name gateway_state old_state new_state exit_reason restart_requested active_agents gateway_busy gateway_drainable platform_count fatal_platform_count version supervision_mode"),
        Some("gateway_diagnostic")=>("gateway_diagnostic","name subsystem error_class error_code platform old_state new_state version severity"),
        Some("cron_execution")=>("cron_execution","status job_key source duration_ms delivery_outcome error_class"),
        _=>return json!({"amateras.event":"unknown"}),
    };
    let mut out = json!({"amateras.event":kind});
    for key in keys.split_whitespace() {
        let value = &e[key];
        let allowed = match value {
            Value::Bool(_) | Value::Number(_) => true,
            Value::String(s) if key == "job_key" => s.strip_prefix("sha256:").is_some_and(|part| {
                part.len() == 24 && part.bytes().all(|c| c.is_ascii_hexdigit())
            }),
            Value::String(s) => s.len() <= 128 && redact_for_export(s) == *s,
            _ => false,
        };
        if allowed {
            out[format!("amateras.{key}")] = value.clone();
        }
    }
    out
}
pub fn project_batch(events: &[MonitoringEvent]) -> Vec<Value> {
    events.iter().map(span_attrs).collect()
}

crate::native::failure::named! {
    OTLPUnavailable: ["RuntimeError", "Exception"],
}

pub const ORDERED_SIGNAL_SUFFIXES: &[&str] = &["/v1/traces", "/v1/metrics"];

crate::native::patterns::compiled!(
    SAFE_RESOURCE_VALUE_PATTERN,
    r#"\A(?:^[A-Za-z0-9._:/-]{1,128}$)\z"#
);

crate::native::inputs::required! {
    Sdk {
        batch_span_processor ["BatchSpanProcessor"],
        otlpspan_exporter ["OTLPSpanExporter"],
        resource ["Resource"],
        tracer_provider ["TracerProvider"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Otlp {
        enabled,
        endpoint,
    }
}
