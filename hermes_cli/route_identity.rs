//! Conservative comparison only. Never use the normalized form as a request URL.
use std::net::Ipv6Addr;

pub fn normalize_route_base_url(raw: &str) -> String {
    normalize(raw).unwrap_or_else(|| raw.into())
}

fn normalize(raw: &str) -> Option<String> {
    if raw.bytes().any(|b| b <= 32) {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    if !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let rest = rest.split('#').next()?;
    let (authority, suffix) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let (userinfo, server) = authority
        .rfind('@')
        .map_or(("", authority), |i| authority.split_at(i + 1));
    let (mut host, port) = if let Some(addr) = server.strip_prefix('[') {
        let (addr, tail) = addr.split_once(']')?;
        let (ip, zone) = addr.split_at(addr.find('%').unwrap_or(addr.len()));
        ip.parse::<Ipv6Addr>().ok()?;
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?)
        };
        (format!("[{}{zone}]", ip.to_ascii_lowercase()), port)
    } else {
        let (name, port) = server
            .split_once(':')
            .map_or((server, None), |(n, p)| (n, Some(p)));
        if name.is_empty() || name.contains(['[', ']', '\\']) || !name.is_ascii() {
            return None;
        }
        let (name, zone) = name.split_at(name.find('%').unwrap_or(name.len()));
        (format!("{}{zone}", name.to_ascii_lowercase()), port)
    };
    if let Some(p) = port.filter(|p| !p.is_empty()) {
        if !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = p.parse::<u16>().ok()?;
        if !matches!((scheme.as_str(), port), ("http", 80) | ("https", 443)) {
            host.push_str(&format!(":{port}"))
        }
    }
    let suffix = if suffix.contains('?') {
        suffix
    } else {
        suffix.strip_suffix('/').unwrap_or(suffix)
    };
    Some(format!("{scheme}://{userinfo}{host}{suffix}"))
}

crate::hermes_cli::config::readers! {
    Cfg {
        providers,
        custom_providers,
    }
    ModelCfg {
        base_url,
        provider,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        providers || {},
    }
    ModelCfg {
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        custom_providers,
    }
    Prior {
        base_url,
        provider || "",
    }
}

crate::native::inputs::normalized! {
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Prior {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}
