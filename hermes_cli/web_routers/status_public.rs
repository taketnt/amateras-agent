use crate::gateway::status_report::public::{public_exit_reason_for_state, public_platform_entry};
use serde_json::Value;
pub fn redact_status_for_unverified(status: &mut Value) {
    if !status.is_object() {
        *status = serde_json::json!({})
    }
    let entries = status["gateway_platforms"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, v)| (key.clone(), public_platform_entry(v)))
        .collect();
    status["gateway_platforms"] = Value::Object(entries);
    status["gateway_exit_reason"] = public_exit_reason_for_state(
        &status["gateway_exit_reason"],
        status["gateway_state"].as_str(),
    )
    .into();
    status["multiplex_standalone_reason"] = Value::Null;
}

crate::native::inputs::fields! {
    @module option_inputs;
    Status {
        gateway_exit_reason,
        gateway_platforms || {},
        gateway_state,
    }
}

crate::native::inputs::assign! {
    Status {
        set_gateway_exit_reason ["gateway_exit_reason"],
        set_gateway_platforms ["gateway_platforms"],
        set_multiplex_standalone_reason ["multiplex_standalone_reason"] => null,
    }
}
