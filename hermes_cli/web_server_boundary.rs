use super::dashboard_auth::request_utils::Origin;
pub fn check_origin(expected: &Origin, host: &str, origin: Option<&str>) -> Result<(), u16> {
    if !expected.matches_host(host)
        || origin.is_some_and(|raw| Origin::parse(raw).as_ref() != Some(expected))
    {
        return Err(403);
    }
    Ok(())
}

pub fn matches_loopback_host_values(value: &str) -> bool {
    matches!(value, "localhost" | "127.0.0.1" | "::1")
}

pub fn matches_relay_headers(value: &str) -> bool {
    matches!(
        value,
        "forwarded"
            | "x-forwarded-for"
            | "x-forwarded-host"
            | "x-forwarded-proto"
            | "x-forwarded-port"
            | "x-forwarded-server"
            | "x-forwarded-prefix"
            | "x-real-ip"
            | "cf-connecting-ip"
            | "cf-ray"
            | "true-client-ip"
            | "via"
    )
}

pub fn matches_loopback_hosts(value: &str) -> bool {
    matches!(value, "127.0.0.1" | "::1" | "localhost" | "testclient")
}

pub const DESKTOP_ATTACHMENT_WS_MAX_BYTES: usize = 384 * 1024 * 1024;
