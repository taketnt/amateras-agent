//! Post-delivery hooks belong to the specific run, not the session.
use serde_json::Value;
use std::time::Duration;
pub fn turn_run_generation(event: &Value) -> Option<i64> {
    event["_amateras_run_generation"].as_i64()
}
pub type Callback = Box<dyn FnOnce() + Send + 'static>;
/// Take once. A late hook cannot delay the caller beyond its timeout.
pub fn run_post_delivery_callback(slot: &mut Option<Callback>, timeout: Duration) {
    let Some(callback) = slot.take() else { return };
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback));
            let _ = send.send(());
        })
        .is_ok()
    {
        let _ = receive.recv_timeout(timeout);
    }
}
