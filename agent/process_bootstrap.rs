//! Resolve transport settings from a supplied environment, without changing the process.
use super::proxy_bypass::{first_proxy_env_value, loopback, should_bypass_proxy, split_host_port};
use std::collections::BTreeMap;
pub struct NetworkPolicy<'a> {
    pub proxy: Option<&'a str>,
    pub codex_cloud: bool,
    pub keepalive_seconds: u64,
}
pub fn network_policy<'a>(url: &str, env: &'a BTreeMap<String, String>) -> NetworkPolicy<'a> {
    let (host, _) = split_host_port(url);
    let direct = loopback(url)
        || ["NO_PROXY", "no_proxy"]
            .iter()
            .filter_map(|k| env.get(*k))
            .any(|s| should_bypass_proxy(url, s));
    let proxy = if direct {
        None
    } else {
        first_proxy_env_value(env)
    };
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    NetworkPolicy {
        proxy,
        codex_cloud: host == "chatgpt.com" && path.contains("/backend-api/codex"),
        keepalive_seconds: 20,
    }
}

pub const SHARED_TRANSPORTS_MAX: usize = 32;
pub const DEFAULT_KEEPALIVE_EXPIRY: f64 = 20.0;
