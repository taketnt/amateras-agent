use std::net::{Ipv4Addr, Ipv6Addr};
pub fn is_same_origin_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
}
pub fn is_safe_next_path(path: &str) -> bool {
    is_same_origin_path(path)
        && !["/login", "/auth/", "/api/auth/"]
            .iter()
            .any(|p| path.starts_with(p))
        && !path
            .split('?')
            .next()
            .unwrap_or("")
            .split('/')
            .any(|s| matches!(s, ".." | ".") || s.contains('%'))
}
pub fn extract_bearer(value: &str) -> Option<&str> {
    let (kind, token) = value.split_once(' ')?;
    (kind.eq_ignore_ascii_case("bearer")
        && !token.is_empty()
        && token.bytes().all(|b| b.is_ascii_graphic() && b != b','))
    .then_some(token)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub secure: bool,
    pub host: String,
    pub port: u16,
}
impl Origin {
    pub fn parse(url: &str) -> Option<Self> {
        let (scheme, authority) = url.split_once("://")?;
        let secure = match scheme {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        if authority.is_empty() || authority.len() > 261 || !authority.is_ascii() {
            return None;
        }
        let (host, rest) = if let Some(raw) = authority.strip_prefix('[') {
            let (v6, tail) = raw.split_once(']')?;
            (v6.parse::<Ipv6Addr>().ok()?.to_string(), tail)
        } else {
            let end = authority.find(':').unwrap_or(authority.len());
            let h = &authority[..end];
            if h.len() > 253
                || h.split('.').any(|l| {
                    l.is_empty()
                        || l.len() > 63
                        || l.starts_with('-')
                        || l.ends_with('-')
                        || !l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
            {
                return None;
            }
            if h.split('.').next_back()?.parse::<u64>().is_ok() && h.parse::<Ipv4Addr>().is_err() {
                return None;
            }
            (h.to_ascii_lowercase(), &authority[end..])
        };
        let port = if rest.is_empty() {
            if secure {
                443
            } else {
                80
            }
        } else {
            let n = rest.strip_prefix(':')?;
            if !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            n.parse::<u16>().ok().filter(|n| *n > 0)?
        };
        Some(Self { secure, host, port })
    }
    pub fn matches_host(&self, authority: &str) -> bool {
        let scheme = if self.secure { "https" } else { "http" };
        Self::parse(&format!("{scheme}://{authority}")).as_ref() == Some(self)
    }
}
