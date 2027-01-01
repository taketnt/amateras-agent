use serde_json::{json, Value};
pub const DISPATCH_UNRECORDED: &str = "tool_dispatch_unrecorded";
pub const DISPATCH_INTERRUPTED: &str = "tool_dispatch_interrupted";
pub fn owner_requests_tool_dispatch(frame: &Value) -> bool {
    frame["policy"]["request_json"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .is_some_and(|r| r["tool_dispatch_v1"]["before_handler"] == true)
}
pub fn refuse_unrecorded_dispatch(
    id: &str,
    stopped: impl Fn() -> bool,
    record: impl FnOnce() -> Result<(), String>,
) -> Result<(), Value> {
    let check = || {
        if stopped() {
            Err(
                json!({"error":DISPATCH_INTERRUPTED,"message":"Tool was not executed. Turn interrupted.","executed":false}),
            )
        } else {
            Ok(())
        }
    };
    check()?;
    if id.is_empty() || record().is_err() {
        return Err(
            json!({"error":DISPATCH_UNRECORDED,"message":"Tool was not executed. Amateras could not durably record the pending call.","executed":false}),
        );
    }
    check()
}

crate::native::inputs::required! {
    Frame {
        policy,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Asked {
        before_handler,
    }
}

crate::native::inputs::checks! {
    Asked {
        before_handler_is_true ["before_handler"] eq => true,
    }
}
