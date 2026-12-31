//! Match host, port, domain and literal IP ranges without performing DNS lookups.
use std::{collections::BTreeMap, net::IpAddr};
pub const KEYS: [&str; 6] = [
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "https_proxy",
    "http_proxy",
    "all_proxy",
];
pub fn first_proxy_env_value(env: &BTreeMap<String, String>) -> Option<&str> {
    KEYS.iter()
        .filter_map(|k| env.get(*k))
        .map(|s| s.trim())
        .find(|v| !v.is_empty())
}
pub fn split_host_port(value: &str) -> (String, Option<u16>) {
    let raw = value.trim();
    let authority = raw
        .split_once("://")
        .map(|(_, v)| v)
        .unwrap_or_else(|| raw.strip_prefix("//").unwrap_or(raw))
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((ip, tail)) = rest.split_once(']') else {
            return (String::new(), None);
        };
        if !tail.is_empty() && !tail.starts_with(':') {
            return (String::new(), None);
        }
        return (
            ip.to_ascii_lowercase(),
            tail.strip_prefix(':').and_then(|p| p.parse().ok()),
        );
    }
    if authority.matches(':').count() == 1 {
        if let Some((host, port)) = authority.split_once(':') {
            return (host.to_ascii_lowercase(), port.parse().ok());
        }
    }
    (authority.to_ascii_lowercase(), None)
}
pub fn loopback(host: &str) -> bool {
    let (host, _) = split_host_port(host);
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
fn in_network(host: &str, network: &str, bits: u32) -> bool {
    match (host.parse::<IpAddr>(), network.parse::<IpAddr>()) {
        (Ok(IpAddr::V4(a)), Ok(IpAddr::V4(b))) if bits <= 32 => {
            (u32::from(a) ^ u32::from(b)).leading_zeros() >= bits
        }
        (Ok(IpAddr::V6(a)), Ok(IpAddr::V6(b))) if bits <= 128 => {
            (u128::from(a) ^ u128::from(b)).leading_zeros() >= bits
        }
        _ => false,
    }
}
pub fn entry_matches(entry: &str, host: &str, port: Option<u16>) -> bool {
    let entry = entry.trim();
    if host.is_empty() || entry.is_empty() {
        return false;
    }
    if entry == "*" {
        return true;
    }
    if let Some((net, bits)) = entry.split_once('/') {
        return bits.parse().is_ok_and(|n| in_network(host, net, n));
    }
    let (token, p) = split_host_port(entry);
    if p.is_some() && p != port {
        return false;
    }
    if let Ok(ip) = token.parse::<IpAddr>() {
        return host.parse::<IpAddr>() == Ok(ip);
    }
    let suffix = token.trim_start_matches('*').trim_start_matches('.');
    !suffix.is_empty()
        && (host.eq_ignore_ascii_case(suffix)
            || host.to_ascii_lowercase().ends_with(&format!(".{suffix}")))
}
pub fn should_bypass_proxy(target: &str, exclusions: &str) -> bool {
    let (host, port) = split_host_port(target);
    exclusions
        .split(',')
        .any(|entry| entry_matches(entry, &host, port))
}
pub fn add_loopback(env: &mut BTreeMap<String, String>) {
    for key in ["NO_PROXY", "no_proxy"] {
        let existing = env
            .get(key)
            .or_else(|| {
                env.get(if key == "NO_PROXY" {
                    "no_proxy"
                } else {
                    "NO_PROXY"
                })
            })
            .map(String::as_str)
            .unwrap_or_default();
        let mut entries: Vec<_> = existing
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        for host in ["localhost", "127.0.0.1", "::1"] {
            if !entries.contains(&host) {
                entries.push(host)
            }
        }
        env.insert(key.into(), entries.join(","));
    }
}
