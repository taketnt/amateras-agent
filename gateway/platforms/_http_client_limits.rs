//! HTTP connection pool settings for the platform's injected HTTP client.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HttpLimits {
    pub max_keepalive_connections: usize,
    pub keepalive_expiry: f64,
}
impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            max_keepalive_connections: 10,
            keepalive_expiry: 2.0,
        }
    }
}
pub fn platform_httpx_limits() -> HttpLimits {
    let mut limits = HttpLimits::default();
    if let Some(n) = std::env::var("AMATERAS_GATEWAY_HTTPX_MAX_KEEPALIVE")
        .ok()
        .and_then(|s| s.trim().parse().ok())
    {
        limits.max_keepalive_connections = n;
    }
    if let Some(seconds) = std::env::var("AMATERAS_GATEWAY_HTTPX_KEEPALIVE_EXPIRY")
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0)
    {
        limits.keepalive_expiry = seconds;
    }
    limits
}

pub const DEFAULT_KEEPALIVE_EXPIRY_S: f64 = 2.0;
pub const DEFAULT_MAX_KEEPALIVE: usize = 10;
