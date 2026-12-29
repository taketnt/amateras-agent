use super::call_failures::{CallFailure, FailureKind};
pub fn reply_lost(exc: &CallFailure, status: Option<u16>) -> bool {
    let status = status.or(exc.status);
    if matches!(status, Some(400..=499)) || exc.never_dispatched() {
        return false;
    }
    if matches!(
        exc.kind,
        FailureKind::Timeout
            | FailureKind::Interrupted
            | FailureKind::Closed
            | FailureKind::StdioExited
            | FailureKind::Cancelled
            | FailureKind::Parse
            | FailureKind::Transport
    ) {
        return true;
    }
    let text = exc.message.trim().to_ascii_lowercase();
    match exc.code {
        Some(-32001) if text.starts_with("request ") && text.ends_with(" timed out") => true,
        Some(-32000) if text == "connection closed" || text.starts_with("sse stream ") => true,
        Some(-32700) if text.starts_with("failed to parse ") => true,
        Some(-32603)
            if status.is_some_and(|v| v >= 500) && text == "server returned an error response" =>
        {
            true
        }
        _ => exc.causes.iter().any(|cause| reply_lost(cause, status)),
    }
}
pub fn lost_reply_message(server: &str) -> String {
    format!("MCP server '{server}' may already have applied this operation. The outcome is UNKNOWN. Amateras did not resend the call. Check its effect independently before retrying.")
}
