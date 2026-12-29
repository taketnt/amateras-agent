//! Diagnostic snapshot only. Acquire a retirement permit before stopping a backend.
use serde_json::{json, Value};
use std::sync::Once;

static INPUT_WARNING: Once = Once::new();

pub fn pending_human_input(
    open_requests: impl FnOnce() -> Option<usize>,
    gateway_approvals: impl FnOnce() -> Option<usize>,
) -> Option<usize> {
    let total = open_requests().and_then(|requests| requests.checked_add(gateway_approvals()?));
    if total.is_none() {
        INPUT_WARNING.call_once(|| eprintln!("Idle proof unavailable for human input requests."));
    }
    total
}

pub fn idle_proof(
    turn_probe: impl FnOnce() -> Value,
    input_probe: impl FnOnce() -> Option<usize>,
) -> Value {
    match turn_probe() {
        Value::Bool(true) => return json!({"idle":false,"reason":"turn_in_flight","detail":null}),
        Value::String(name) if !name.is_empty() => {
            return json!({"idle":false,"reason":"turn_in_flight","detail":name});
        }
        Value::Bool(false) | Value::String(_) => (),
        _ => return json!({"idle":null,"reason":"turn_probe_unavailable"}),
    }
    match input_probe() {
        None => json!({"idle":null,"reason":"input_probe_unavailable"}),
        Some(0) => json!({"idle":true,"reason":null}),
        Some(_) => json!({"idle":false,"reason":"awaiting_human_input"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_verified_empty_ledgers_are_idle() {
        assert!(idle_proof(|| Value::Null, || panic!())["idle"].is_null());
        assert_eq!(idle_proof(|| json!("cron"), || panic!())["detail"], "cron");
        assert!(idle_proof(|| json!(false), || None)["idle"].is_null());
        let pending = || pending_human_input(|| Some(2), || Some(3));
        assert_eq!(pending(), Some(5));
        assert_eq!(idle_proof(|| json!(false), pending)["idle"], false);
        assert_eq!(idle_proof(|| json!(false), || Some(0))["idle"], true);
    }
}
