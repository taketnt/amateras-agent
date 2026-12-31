//! Log only validated authorities. Never render raw path segments, tokens or user info.
const REDACTED: &str = "<unparseable URL redacted>";
fn fit(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    if n <= 3 {
        return ".".repeat(n);
    }
    s.chars().take(n - 3).collect::<String>() + "..."
}
fn render(raw: &str, proxy: bool) -> Option<String> {
    if raw.contains(['\\', '\r', '\n', '\t']) || raw.chars().any(char::is_control) {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(
        scheme.as_str(),
        "http" | "https" | "ws" | "wss" | "socks5" | "socks5h" | "socks4"
    ) {
        return None;
    }
    let i = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(i);
    if suffix.contains('@') {
        return None;
    }
    let hostport = authority.rsplit('@').next()?;
    let (host, port) = if let Some(ip) = hostport.strip_prefix('[') {
        let (addr, tail) = ip.split_once(']')?;
        let host = format!("[{}]", addr.parse::<std::net::Ipv6Addr>().ok()?);
        (
            host,
            if tail.is_empty() {
                None
            } else {
                Some(tail.strip_prefix(':')?)
            },
        )
    } else {
        let (host, port) = hostport
            .split_once(':')
            .map_or((hostport, None), |(h, p)| (h, Some(p)));
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };
    let mut out = format!("{scheme}://{host}");
    if let Some(p) = port {
        if !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out.push_str(&format!(":{}", p.parse::<u16>().ok()?));
    }
    if !proxy && !matches!(suffix.split(['?', '#']).next(), Some("" | "/")) {
        out.push_str("/...")
    }
    Some(out)
}
fn safe(raw: &str, n: usize, proxy: bool) -> String {
    if raw.is_empty() {
        return String::new();
    }
    render(raw, proxy).map_or_else(|| REDACTED.chars().take(n).collect(), |s| fit(&s, n))
}
pub fn safe_url_for_log(raw: &str, max_len: usize) -> String {
    safe(raw, max_len, false)
}
pub fn safe_proxy_url_for_log(raw: &str, max_len: usize) -> String {
    safe(raw, max_len, true)
}
pub fn log_safe_path(path: &str) -> String {
    path.chars()
        .take(200)
        .map(|c| {
            if c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                '?'
            } else {
                c
            }
        })
        .collect()
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("NO_PROXY", InputType::Text, None)]
};
