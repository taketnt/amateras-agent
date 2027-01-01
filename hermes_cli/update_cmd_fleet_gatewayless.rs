//! An unknown gateway state never excuses a pending restart.
use serde_json::Value;

pub fn runtime_outside_gateway_evidence(
    runtime: &Value,
    defer_manual: &mut impl FnMut(&Value) -> bool,
) -> bool {
    if !matches!(runtime["kind"].as_str(), Some("serve" | "dashboard")) {
        return false;
    }
    match runtime["supervisor"].as_str() {
        Some("manual-serve") => {
            runtime["restart_via"] == "respawn-argv"
                && runtime["detail"].is_object()
                && defer_manual(runtime)
        }
        Some("desktop" | "desktop-ssh" | "systemd" | "launchd" | "windows-service" | "service") => {
            true
        }
        _ => false,
    }
}

pub fn host_owes_no_gateway_restart(
    records: impl IntoIterator<Item = Option<Value>>,
    inventory: impl FnOnce() -> Vec<Value>,
    mut defer_manual: impl FnMut(&Value) -> bool,
) -> bool {
    for record in records.into_iter().flatten() {
        if !matches!(
            record["gateway_state"].as_str(),
            Some("stopped" | "startup_failed")
        ) {
            return false;
        }
    }
    inventory()
        .iter()
        .all(|r| runtime_outside_gateway_evidence(r, &mut defer_manual))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        gateway_state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        kind,
        supervisor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_state_and_unrecorded_obligations_block_completion() {
        assert!(!host_owes_no_gateway_restart(
            [Some(json!({}))],
            || panic!(),
            |_| panic!()
        ));
        let manual = json!({"kind":"serve","supervisor":"manual-serve",
            "restart_via":"respawn-argv","detail":{}});
        for accepted in [false, true] {
            let ok = host_owes_no_gateway_restart(
                [None, Some(json!({"gateway_state":"stopped"}))],
                || vec![manual.clone()],
                |_| accepted,
            );
            assert_eq!(ok, accepted);
        }
    }
}
