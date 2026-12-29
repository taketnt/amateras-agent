//! Provider base URLs and origin comparisons. Bare host[:port]/path is
//! supported for configuration only. Network callers must use url_safety.
use std::net::{Ipv4Addr, Ipv6Addr};

pub(super) struct Parts<'a> {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub authority: &'a str,
    pub suffix: &'a str,
}
impl Parts<'_> {
    pub fn effective_port(&self) -> u16 {
        self.port.unwrap_or(match self.scheme.as_str() {
            "http" => 80,
            "https" => 443,
            _ => 0,
        })
    }
}
fn port(s: &str) -> Result<u16, &'static str> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return Err("invalid port");
    }
    s.parse().map_err(|_| "invalid port")
}
fn hostname(host: &str) -> Result<String, &'static str> {
    let name = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if name.is_empty() {
        return Err("URL has no host");
    }
    if name.len() > 253
        || name.split('.').any(|s| {
            s.is_empty()
                || s.len() > 63
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
    {
        return Err("invalid character or empty label in host");
    }
    // Do not allow OS resolvers or URL clients to reinterpret abbreviated,
    // octal, hexadecimal or integer address spellings differently.
    if name.parse::<Ipv4Addr>().is_err()
        && name.split('.').all(|s| {
            s.bytes().all(|b| b.is_ascii_digit())
                || s.strip_prefix("0x")
                    .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    {
        return Err("ambiguous numeric host");
    }
    Ok(name)
}
pub(super) fn parse(raw: &str, require_http: bool) -> Result<Parts<'_>, &'static str> {
    let raw = raw.trim_matches(|c: char| c.is_ascii_whitespace());
    if raw.chars().any(char::is_control) {
        return Err("control character in URL");
    }
    let (scheme, rest) = match raw.split_once("://") {
        Some((s, r))
            if s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) =>
        {
            (s.to_ascii_lowercase(), r)
        }
        _ if require_http => return Err("authority not introduced by //"),
        _ => (String::new(), raw),
    };
    if require_http && !matches!(scheme.as_str(), "http" | "https") {
        return Err("not an http(s) URL");
    }
    let (authority, suffix) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if authority.contains('\\') {
        return Err("backslash in authority");
    }
    if authority.contains('@') {
        return Err("userinfo in authority");
    }
    if authority.contains('%') {
        return Err("percent-encoding in host");
    }
    if authority.chars().any(char::is_whitespace) {
        return Err("whitespace in host");
    }
    let (host, port) = if let Some(v) = authority.strip_prefix('[') {
        let (ip, end) = v.split_once(']').ok_or("invalid IPv6 address")?;
        let ip = ip
            .parse::<Ipv6Addr>()
            .map_err(|_| "bracketed host is not an IPv6 address")?;
        let p = if end.is_empty() {
            None
        } else {
            Some(port(end.strip_prefix(':').ok_or("invalid port")?)?)
        };
        (ip.to_string(), p)
    } else {
        let (h, p) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(port(p)?)),
            None => (authority, None),
        };
        (hostname(h)?, p)
    };
    if require_http && port == Some(0) {
        return Err("invalid port");
    }
    Ok(Parts {
        scheme,
        host,
        port,
        authority,
        suffix,
    })
}
pub fn base_url_hostname(base_url: &str) -> String {
    parse(base_url, false).map(|p| p.host).unwrap_or_default()
}
pub fn base_url_path(base_url: &str) -> String {
    let Ok(p) = parse(base_url, false) else {
        return String::new();
    };
    let path = p.suffix.split(['?', '#']).next().unwrap_or_default();
    let last = path.rfind('/').map_or(0, |i| i + 1);
    let path = path[last..].find(';').map_or(path, |i| &path[..last + i]);
    path.trim_end_matches('/').to_lowercase()
}
pub fn base_url_origin(base_url: &str) -> (String, String, u16) {
    let Ok(p) = parse(base_url, false) else {
        return Default::default();
    };
    let port = p.effective_port();
    (p.scheme, p.host, port)
}
pub fn same_base_url_origin(a: &str, b: &str) -> bool {
    let origin = base_url_origin(a);
    !origin.1.is_empty() && origin == base_url_origin(b)
}
pub fn base_url_host_matches(base_url: &str, domain: &str) -> bool {
    let host = base_url_hostname(base_url);
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    !domain.is_empty()
        && (host == domain || host.strip_suffix(&domain).is_some_and(|s| s.ends_with('.')))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn domain_match_uses_labels_only() {
        assert!(base_url_host_matches(
            "API.Example.test.:8181/v1",
            "example.test."
        ));
        for s in [
            "https://example.test.invalid/",
            "https://invalid/example.test",
            "evil-example.test",
            "https://bad@example.test",
            "https://example.test:65536",
        ] {
            assert!(!base_url_host_matches(s, "example.test"))
        }
    }
    #[test]
    fn origins_and_paths() {
        assert!(same_base_url_origin(
            "HTTPS://EXAMPLE.TEST/v1",
            "https://example.test:443/"
        ));
        assert!(!same_base_url_origin(
            "http://example.test:443",
            "https://example.test"
        ));
        assert!(!same_base_url_origin("https://h:bad", "https://h:bad"));
        assert_eq!(
            base_url_origin("[::1]:8000/x"),
            ("".into(), "::1".into(), 8000)
        );
        assert_eq!(base_url_path("example.test/V1/Chats/?a=1#hi"), "/v1/chats");
        assert_eq!(base_url_path("example.test/V1;version=1"), "/v1")
    }
}
