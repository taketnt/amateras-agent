//! Structured local events. Constructors are restricted to monitoring producers.
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
#[derive(Clone, Debug)]
pub struct MonitoringEvent(Value);
#[derive(Clone, Copy)]
pub(super) enum Kind {
    GatewayHealth,
    GatewayDiagnostic,
    CronExecution,
}
impl MonitoringEvent {
    pub(super) fn new(kind: Kind, fields: Value) -> Self {
        let mut row = match kind {
            Kind::GatewayHealth => {
                json!({"event":"gateway_health","name":null,"gateway_state":null,
                "old_state":null,"new_state":null,"exit_reason":null,"restart_requested":null,"active_agents":0,
                "gateway_busy":false,"gateway_drainable":false,"platform_count":0,"fatal_platform_count":0,
                "profile":null,"install_id":null,"version":null,"supervision_mode":null,"pid":null})
            }
            Kind::GatewayDiagnostic => {
                json!({"event":"gateway_diagnostic","name":null,"subsystem":null,
                "error_class":"unknown","error_code":null,"platform":null,"old_state":null,"new_state":null,
                "profile":null,"version":null,"severity":"warning","source_logger":null})
            }
            Kind::CronExecution => {
                json!({"event":"cron_execution","status":"unknown","job_key":null,
                "source":"unknown","duration_ms":null,"delivery_outcome":null,"error_class":null})
            }
        };
        for (k, v) in fields.as_object().into_iter().flatten() {
            if k != "event" && row.get(k).is_some() && !v.is_object() && !v.is_array() {
                row[k] = v.clone();
            }
        }
        row["ts_ns"] = json!(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .min(u64::MAX as u128) as u64);
        Self(row)
    }
    pub fn to_dict(&self) -> Value {
        self.0.clone()
    }
    pub fn fields(&self) -> &Value {
        &self.0
    }
}
