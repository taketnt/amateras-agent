//! Snapshot the current generation only. Outstanding approvals take precedence.
use serde_json::Value;
pub fn bot_chat_state(
    retiring: bool,
    draining: bool,
    live: Option<&Value>,
    controls: &[Value],
) -> &'static str {
    if retiring || draining {
        return "paused";
    }
    let Some(handle) = live.filter(|v| v["execution_state"] == "running") else {
        return "idle";
    };
    let waiting = |kind: &str| {
        controls.iter().any(|p| {
            p["kind"] == kind
                && (p["session_id"].is_null() || p["session_id"] == handle["session_id"])
                && (p["execution_generation"].is_null()
                    || p["execution_generation"] == handle["execution_generation"])
        })
    };
    if waiting("approval") {
        "waiting_approval"
    } else if waiting("clarify") {
        "waiting_clarify"
    } else {
        "working"
    }
}

#[test]
fn pause_and_approval_precede_other_states() {
    use serde_json::json;
    let live = json!({"session_id":"s","execution_generation":2,"execution_state":"running"});
    let controls = [
        json!({"kind":"approval","session_id":"other"}),
        json!({"kind":"approval","execution_generation":1}),
        json!({"kind":"clarify"}),
        json!({"kind":"approval","session_id":"s","execution_generation":2}),
    ];
    for (retiring, draining) in [(true, false), (false, true)] {
        assert_eq!(
            bot_chat_state(retiring, draining, None, &controls),
            "paused"
        );
    }
    assert_eq!(bot_chat_state(false, false, None, &controls), "idle");
    assert_eq!(
        bot_chat_state(
            false,
            false,
            Some(&json!({"execution_state":"waiting"})),
            &controls
        ),
        "idle"
    );
    for (len, expected) in [
        (2, "working"),
        (3, "waiting_clarify"),
        (4, "waiting_approval"),
    ] {
        assert_eq!(
            bot_chat_state(false, false, Some(&live), &controls[..len]),
            expected
        );
    }
}
