use std::time::Duration;
pub struct AckResult {
    pub success: bool,
    pub retryable: bool,
    pub timeout: bool,
}
/// A read timeout can follow a successful post. Avoid a second reply in that case.
pub fn send_restart_ack(
    platform: Option<&str>,
    send: impl FnOnce(Duration) -> Option<AckResult>,
) -> bool {
    if matches!(platform, None | Some("local")) {
        return false;
    }
    send(Duration::from_secs(10))
        .is_some_and(|result| result.success || result.timeout && !result.retryable)
}
