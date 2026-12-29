//! Classify supplied provider endpoints without probing them.
use std::net::{IpAddr, Ipv6Addr};

pub(crate) struct Endpoint<'a> {
    pub netloc: String,
    pub host: String,
    pub path: &'a str,
}

pub(crate) fn parse_endpoint(s: &str) -> Option<Endpoint<'_>> {
    if s.chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = s.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let origin = rest.split(['?', '#']).next()?;
    let boundary = origin.find('/').unwrap_or(origin.len());
    let (authority, path) = origin.split_at(boundary);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(raw) = authority.strip_prefix('[') {
        let (ip, tail) = raw.split_once(']')?;
        ip.parse::<Ipv6Addr>().ok()?;
        (
            ip,
            if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':')?)
            },
        )
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return None;
        }
        (host.strip_suffix('.').unwrap_or(host), port)
    };
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return None;
    }
    if let Some(p) = port {
        if !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().ok()? == 0 {
            return None;
        }
    }
    Some(Endpoint {
        netloc: authority.to_ascii_lowercase(),
        host: host.to_ascii_lowercase(),
        path,
    })
}

fn domain(host: &str, suffix: &str) -> bool {
    host == suffix || host.strip_suffix(suffix).is_some_and(|p| p.ends_with('.'))
}

fn dual_surface(host: &str) -> bool {
    ["minimax.io", "minimax.chat", "minimaxi.com"]
        .iter()
        .any(|s| domain(host, s))
        || host.starts_with("api.minimax.")
}

pub fn is_dual_surface_anthropic_host(url: &str) -> bool {
    parse_endpoint(url).is_some_and(|p| dual_surface(&p.host))
}

pub fn to_openai_base_url(base_url: &str) -> String {
    let raw = base_url.trim();
    if raw.contains(['?', '#']) {
        return raw.into();
    }
    let url = raw.trim_end_matches('/');
    let Some(p) = parse_endpoint(url) else {
        return url.into();
    };
    if p.host == "api.actual.inc" {
        return if p.path.is_empty() {
            format!("{url}/v1")
        } else {
            url.into()
        };
    }
    if let Some(root) = url.strip_suffix("/anthropic") {
        if domain(&p.host, "open.bigmodel.cn") || domain(&p.host, "api.z.ai") {
            return format!("{root}/coding/paas/v4");
        }
        if dual_surface(&p.host) {
            return format!("{root}/v1");
        }
    }
    if domain(&p.host, "api.kimi.com") && p.path.ends_with("/coding") {
        return format!("{url}/v1");
    }
    url.into()
}

pub fn is_anthropic_compatible_host(url: &str) -> bool {
    parse_endpoint(url).is_some_and(|p| {
        let path = p.path.trim_end_matches('/').to_ascii_lowercase();
        p.host == "api.anthropic.com"
            || path.ends_with("/anthropic")
            || path.ends_with("/anthropic/v1")
    })
}

pub(crate) fn loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub fn is_aux_anthropic_target(url: &str) -> bool {
    is_anthropic_compatible_host(url)
        || parse_endpoint(url)
            .is_some_and(|p| loopback(&p.host) && matches!(p.path.trim_matches('/'), "" | "v1"))
}
