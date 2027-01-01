use crate::hermes_cli::web_upload_limit;
pub const AUTH_BODY_LIMIT: usize = 64 * 1024;
pub fn limit(method: &str, path: &str, maximum: usize) -> usize {
    if method == "POST" && path.starts_with("/api/ops/transfer/") {
        return maximum.min(crate::hermes_cli::web_routers::transfer::BODY_MAX);
    }
    if path.starts_with("/auth/") {
        return maximum.min(AUTH_BODY_LIMIT);
    }
    web_upload_limit::body_limit(true, "http", method, path, "").map_or(maximum, |n| n.min(maximum))
}
pub fn declared(value: Option<&str>, cap: usize) -> Result<Option<usize>, u16> {
    let Some(raw) = value else { return Ok(None) };
    if raw.is_empty() || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return Err(400);
    }
    if web_upload_limit::declares_more_than(raw, cap) {
        return Err(413);
    }
    raw.parse::<usize>().map(Some).map_err(|_| 413)
}

pub fn request_limit(route: &crate::hermes_cli::web_server::Route, maximum: usize) -> usize {
    if matches!(route.method, "GET" | "HEAD" | "WEBSOCKET") {
        0
    } else {
        limit(route.method, route.pattern, maximum)
    }
}
