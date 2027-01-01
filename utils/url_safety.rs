//! URL validation and pinning for direct HTTP transports. No process-global
//! DNS, proxy, environment or network access. Validate every redirect afresh.
use super::urls::{parse, Parts};
use std::fmt::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (compatible; AmaterasAgent/1.0)";
pub const MAX_SSRF_CONNECT_IPS: usize = 8;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocked {
    Syntax(&'static str),
    Metadata,
    NonPublic,
    Resolution,
    NoAddresses,
    InvalidRange,
}

fn http_parts(url: &str) -> Result<Parts<'_>, &'static str> {
    let p = parse(url, true)?;
    // No IDNA codec is linked. Refuse names whose normalization would depend
    // on an internationalized-label implementation in the downstream client.
    if p.host.split('.').any(|s| s.starts_with("xn--")) {
        return Err("internationalized host unsupported");
    }
    Ok(p)
}
pub fn http_url_syntax_error(url: &str) -> Option<&'static str> {
    http_parts(url).err()
}
fn quote(raw: &str, query: bool, out: &mut String) {
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/%:@!$&'()*+,;=".contains(&b) || (query && b == b'?')
        {
            out.push(char::from(b))
        } else {
            write!(out, "%{b:02X}").expect("writing to string")
        }
    }
}
fn normalized(parts: &Parts<'_>) -> String {
    let mut out = format!("{}://{}", parts.scheme, parts.authority);
    let (main, fragment) = parts.suffix.split_once('#').unwrap_or((parts.suffix, ""));
    let (path, query) = main.split_once('?').unwrap_or((main, ""));
    quote(path, false, &mut out);
    for (mark, value) in [('?', query), ('#', fragment)] {
        if !value.is_empty() {
            out.push(mark);
            quote(value, true, &mut out)
        }
    }
    out
}
/// Formatting only. Never use normalization as a safety verdict.
pub fn normalize_url_for_request(url: &str) -> String {
    let raw = url.trim();
    let Some((scheme, rest)) = raw.split_once("://") else {
        return raw.to_owned();
    };
    let candidate = format!("{scheme}://{}", rest.trim_start());
    http_parts(&candidate)
        .map(|p| normalized(&p))
        .unwrap_or(candidate)
}

fn v4_prefix(ip: Ipv4Addr, base: [u8; 4], prefix: u8) -> bool {
    u32::from(ip) >> (32 - prefix) == u32::from_be_bytes(base) >> (32 - prefix)
}
fn v6_prefix(ip: Ipv6Addr, base: u128, prefix: u8) -> bool {
    u128::from(ip) >> (128 - prefix) == base
}
fn embedded_ipv4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let n = u128::from(ip);
    if matches!(
        n >> 32,
        0xffff | 0xffff0000 | 0x0064_ff9b_0000_0000_0000_0000
    ) {
        Some(Ipv4Addr::from(n as u32))
    } else {
        None
    }
}
fn rfc6052(ip: Ipv6Addr, prefix: u8) -> Ipv4Addr {
    let n = u128::from(ip);
    if prefix == 96 {
        return Ipv4Addr::from(n as u32);
    }
    let without_u = ((n >> 64) << 56) | (n & ((1 << 56) - 1));
    Ipv4Addr::from((without_u >> (88 - prefix)) as u32)
}
fn metadata_v4(ip: Ipv4Addr) -> bool {
    ip.is_link_local() || ip.octets() == [100, 100, 100, 200]
}
/// Check alternate embedded forms even when private destinations are enabled.
pub fn is_always_blocked_ip(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V4(v) => return metadata_v4(v),
        IpAddr::V6(v) => v,
    };
    if ip == Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254) {
        return true;
    }
    if let Some(v) = embedded_ipv4(ip) {
        return metadata_v4(v);
    }
    let n = u128::from(ip);
    if n >> 112 == 0x2002 {
        return metadata_v4(Ipv4Addr::from((n >> 80) as u32));
    }
    if n >> 96 == 0x20010000 {
        return metadata_v4(Ipv4Addr::from((n >> 64) as u32))
            || metadata_v4(Ipv4Addr::from(!n as u32));
    }
    if n >> 32 == 0 {
        return metadata_v4(Ipv4Addr::from(n as u32));
    }
    v6_prefix(ip, 0x0064_ff9b_0001, 48)
        && [48, 56, 64, 96]
            .into_iter()
            .any(|p| metadata_v4(rfc6052(ip, p)))
}
fn non_public_v4(ip: Ipv4Addr) -> bool {
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || ip.octets()[0] == 0
        || ip.octets()[0] >= 224
        || v4_prefix(ip, [100, 64, 0, 0], 10)
        || v4_prefix(ip, [192, 0, 0, 0], 24)
        || v4_prefix(ip, [192, 88, 99, 0], 24)
        || v4_prefix(ip, [198, 18, 0, 0], 15)
}
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => non_public_v4(v),
        IpAddr::V6(v) => {
            if let Some(ip) = embedded_ipv4(v) {
                return non_public_v4(ip);
            }
            // Restrict to global unicast, excluding protocol assignments, transition
            // and documentation ranges. Unknown special-use families fail closed.
            !v6_prefix(v, 1, 3)
                || v6_prefix(v, 0x2001_0000 >> 9, 23)
                || v6_prefix(v, 0x2001_0db8, 32)
                || v6_prefix(v, 0x2002, 16)
                || v6_prefix(v, 0x3fff0, 20)
        }
    }
}
#[derive(Default, Clone, Debug)]
pub struct UrlPolicy {
    pub allow_private_urls: bool,
    pub public_only: bool,
    fake_ranges: Vec<(u32, u8)>,
}
impl UrlPolicy {
    /// The caller supplies managed policy, AMATERAS_ALLOW_PRIVATE_URLS and
    /// configuration in precedence order. No implicit environment reads.
    pub fn from_settings(managed: Option<bool>, env: Option<&str>, configured: bool) -> Self {
        let env = env.and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        });
        Self {
            allow_private_urls: managed.or(env).unwrap_or(configured),
            ..Default::default()
        }
    }
    /// Explicit synthetic DNS ranges are restricted to the IPv4 benchmark block.
    pub fn add_fake_ip_range(&mut self, cidr: &str) -> Result<(), Blocked> {
        let (host, prefix) = cidr.trim().split_once('/').unwrap_or((cidr.trim(), "32"));
        let ip = host
            .parse::<Ipv4Addr>()
            .map_err(|_| Blocked::InvalidRange)?;
        let prefix = prefix.parse::<u8>().map_err(|_| Blocked::InvalidRange)?;
        if !(15..=32).contains(&prefix) || !v4_prefix(ip, [198, 18, 0, 0], 15) {
            return Err(Blocked::InvalidRange);
        }
        self.fake_ranges
            .push((u32::from(ip) >> (32 - prefix), prefix));
        Ok(())
    }
    fn check(&self, ip: IpAddr) -> Result<(), Blocked> {
        if is_always_blocked_ip(ip) {
            return Err(Blocked::Metadata);
        }
        if !is_blocked_ip(ip) {
            return Ok(());
        }
        if !self.public_only {
            if self.allow_private_urls {
                return Ok(());
            }
            let v4 = match ip {
                IpAddr::V4(v) => Some(v),
                IpAddr::V6(v) => embedded_ipv4(v),
            };
            if v4.is_some_and(|v| {
                self.fake_ranges
                    .iter()
                    .any(|(net, prefix)| u32::from(v) >> (32 - prefix) == *net)
            }) {
                return Ok(());
            }
        }
        Err(Blocked::NonPublic)
    }
}
/// Use the host for Host and TLS SNI, but connect only to the validated
/// socket addresses. Never pass the URL back to a client that re-resolves it.
#[derive(Clone, PartialEq, Eq)]
pub struct PinnedTarget {
    url: String,
    host: String,
    addresses: Vec<SocketAddr>,
}
impl PinnedTarget {
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn addresses(&self) -> &[SocketAddr] {
        &self.addresses
    }
    pub fn connect<T, E>(
        &self,
        mut connect: impl FnMut(SocketAddr) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut addresses = self.addresses.iter().copied();
        let mut result = connect(addresses.next().expect("validated address list"));
        for addr in addresses {
            if result.is_ok() {
                break;
            }
            result = connect(addr)
        }
        result
    }
}
pub trait Resolver {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Blocked>;
}
impl<F: Fn(&str, u16) -> Result<Vec<IpAddr>, Blocked>> Resolver for F {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, Blocked> {
        self(host, port)
    }
}
pub fn resolve_http_target(
    url: &str,
    policy: &UrlPolicy,
    resolver: &dyn Resolver,
) -> Result<PinnedTarget, Blocked> {
    let p = http_parts(url).map_err(Blocked::Syntax)?;
    if matches!(
        p.host.as_str(),
        "metadata.google.internal" | "metadata.goog"
    ) {
        return Err(Blocked::Metadata);
    }
    let port = p.effective_port();
    let answers = match p.host.parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => resolver.resolve(&p.host, port)?,
    };
    let mut addresses = Vec::new();
    for ip in answers {
        // Always inspect the full response, including entries beyond the retry cap.
        policy.check(ip)?;
        let addr = SocketAddr::new(ip, port);
        if addresses.len() < MAX_SSRF_CONNECT_IPS && !addresses.contains(&addr) {
            addresses.push(addr)
        }
    }
    if addresses.is_empty() {
        return Err(Blocked::NoAddresses);
    }
    Ok(PinnedTarget {
        url: normalized(&p),
        host: p.host,
        addresses,
    })
}
pub fn is_safe_url(url: &str, policy: &UrlPolicy, resolver: &dyn Resolver) -> bool {
    resolve_http_target(url, policy, resolver).is_ok()
}
pub fn is_always_blocked_url(url: &str, resolver: &dyn Resolver) -> bool {
    let policy = UrlPolicy {
        allow_private_urls: true,
        ..Default::default()
    };
    resolve_http_target(url, &policy, resolver).is_err()
}

/// Join a redirect location without inheriting any credentials or connection
/// state. Reject ambiguous references and validate the new target separately.
pub fn redirect_target_from_response(
    base: &str,
    is_redirect: bool,
    location: Option<&str>,
    next_request: Option<&str>,
) -> Result<Option<String>, Blocked> {
    if !is_redirect {
        return Ok(None);
    }
    let Some(loc) = location.filter(|s| !s.is_empty()).or(next_request) else {
        return Ok(None);
    };
    if loc.chars().any(char::is_control) || loc.contains('\\') || loc != loc.trim() {
        return Err(Blocked::Syntax("ambiguous redirect"));
    }
    let origin = http_parts(base).map_err(Blocked::Syntax)?;
    let prefix = format!("{}://{}", origin.scheme, origin.authority);
    let current = origin.suffix.split('#').next().unwrap_or_default();
    let path = current.split('?').next().unwrap_or_default();
    let target = if loc.starts_with("//") {
        format!("{}:{loc}", origin.scheme)
    } else if loc.starts_with('#') {
        format!("{prefix}{current}{loc}")
    } else if loc.starts_with('?') {
        format!("{prefix}{path}{loc}")
    } else if loc
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .contains(':')
    {
        loc.to_owned()
    } else {
        let (reference, params) = loc.split_at(loc.find(['?', '#']).unwrap_or(loc.len()));
        let directory = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let joined = if reference.starts_with('/') {
            reference.to_owned()
        } else {
            format!("{directory}/{reference}")
        };
        let mut stack = vec![];
        for segment in joined.split('/').skip(1) {
            match segment {
                "." => {}
                ".." => {
                    stack.pop();
                }
                other => stack.push(other),
            }
        }
        if joined.ends_with("/.") || joined.ends_with("/..") {
            stack.push("")
        }
        format!("{prefix}/{}{params}", stack.join("/"))
    };
    http_parts(&target)
        .map(|p| Some(normalized(&p)))
        .map_err(Blocked::Syntax)
}
pub fn resolve_redirect(
    base: &PinnedTarget,
    location: &str,
    policy: &UrlPolicy,
    resolver: &dyn Resolver,
) -> Result<PinnedTarget, Blocked> {
    let url = redirect_target_from_response(base.url(), true, Some(location), None)?
        .ok_or(Blocked::Syntax("missing location"))?;
    resolve_http_target(&url, policy, resolver)
}

/// A transport must connect to one of the supplied addresses without DNS
/// resolution, automatic redirects, proxy substitution or credential forwarding.
/// TLS identity and the Host header must use the original hostname.
pub trait PinnedGet {
    type Body;
    type Error;
    fn get(&mut self, target: &PinnedTarget) -> Result<Hop<Self::Body>, Self::Error>;
}
pub enum Hop<T> {
    Response(T),
    Redirect(String),
}
#[derive(Debug, PartialEq)]
pub enum FetchError<E> {
    Policy(Blocked),
    Transport(E),
    TooManyRedirects,
    RedirectLoop,
    Downgrade,
}
/// Resolve once per hop, including same-host redirects. No transport callback
/// ever receives an unvalidated location. Only a GET without caller headers.
pub fn guarded_get<C: PinnedGet>(
    url: &str,
    policy: &UrlPolicy,
    resolver: &dyn Resolver,
    max_redirects: usize,
    client: &mut C,
) -> Result<C::Body, FetchError<C::Error>> {
    let mut target = resolve_http_target(url, policy, resolver).map_err(FetchError::Policy)?;
    let mut visited = std::collections::BTreeSet::new();
    let mut remaining = max_redirects.min(20);
    loop {
        if !visited.insert(target.url().to_owned()) {
            return Err(FetchError::RedirectLoop);
        }
        match client.get(&target).map_err(FetchError::Transport)? {
            Hop::Response(data) => return Ok(data),
            Hop::Redirect(location) => {
                remaining = remaining
                    .checked_sub(1)
                    .ok_or(FetchError::TooManyRedirects)?;
                let next = resolve_redirect(&target, &location, policy, resolver)
                    .map_err(FetchError::Policy)?;
                if target
                    .url()
                    .get(..6)
                    .is_some_and(|s| s.eq_ignore_ascii_case("https:"))
                    && next
                        .url()
                        .get(..5)
                        .is_some_and(|s| s.eq_ignore_ascii_case("http:"))
                {
                    return Err(FetchError::Downgrade);
                }
                target = next;
            }
        }
    }
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_ALLOW_PRIVATE_URLS",
        InputType::Text,
        None,
    )]
};

crate::native::failure::named! {
    SSRFConnectionBlocked: ["ValueError", "Exception"],
}

pub const ORDERED_METADATA_V4: &[&str] = &[
    "169.254.169.254",
    "169.254.170.2",
    "169.254.169.253",
    "100.100.100.200",
];

pub const ORDERED_PROXY_ENV_VARS: &[&str] = &[
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
];

pub fn matches_http_schemes(value: &str) -> bool {
    matches!(value, "http" | "https")
}

pub fn matches_trusted_private_ip_hosts(value: &str) -> bool {
    matches!(value, "multimedia.nt.qq.com.cn")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        fake_ip_ranges,
    }
    State {
        pool ["_pool"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Block {
        allow_private_urls,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn no_dns(_: &str, _: u16) -> Result<Vec<IpAddr>, Blocked> {
        panic!("unexpected lookup")
    }
    fn public(_: &str, _: u16) -> Result<Vec<IpAddr>, Blocked> {
        Ok(vec!["8.8.8.8".parse().unwrap()])
    }
    #[test]
    fn http_syntax_and_normalization() {
        assert_eq!(
            normalize_url_for_request(" HTTPS://  example.test/a b/日?q=1?2#友 "),
            "https://example.test/a%20b/%E6%97%A5?q=1?2#%E5%8F%8B"
        );
        for invalid in [
            "file:///x",
            "http:example.test",
            "https://user@example.test",
            "http://example.test:0",
            "http://x:65536",
            "http://[::1]host",
            "https://bad%20host",
            "https://example.test\\x",
            "https://exam\nple.test",
            "https://example..test",
            "https://xn--.test",
            "https://127.1",
            "http://0177.0.0.1",
            "http://0x7f000001",
            "http://2130706433",
            "http://[fe80::1%25zone]",
        ] {
            assert!(http_url_syntax_error(invalid).is_some(), "{invalid}");
            assert!(!is_safe_url(invalid, &UrlPolicy::default(), &no_dns))
        }
    }
    #[test]
    fn address_classes() {
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "127.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "100.100.2.3",
            "203.0.113.2",
            "198.19.1.2",
            "224.0.0.1",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:0:127.0.0.1",
            "64:ff9b::a00:1",
            "2001:db8::1",
            "fc00::1",
            "fe80::1",
            "2002::1",
            "3fff::2",
        ] {
            assert!(is_blocked_ip(ip.parse().unwrap()), "{ip}")
        }
        for ip in [
            "8.8.8.8",
            "2606:4700:4700::1111",
            "64:ff9b::808:808",
            "::ffff:8.8.8.8",
        ] {
            assert!(!is_blocked_ip(ip.parse().unwrap()), "{ip}")
        }
    }
    #[test]
    fn metadata_floor_includes_embedded_addresses() {
        let policy = UrlPolicy::from_settings(Some(true), None, false);
        for literal in [
            "169.254.1.1",
            "100.100.100.200",
            "[fd00:ec2::254]",
            "[::ffff:169.254.169.254]",
            "[::ffff:0:169.254.169.254]",
            "[64:ff9b::a9fe:a9fe]",
            "[2002:a9fe:a9fe::]",
            "[2001:0:a9fe:a9fe::1]",
            "[64:ff9b:1:a9fe:a9:fe00::]",
            "metadata.google.internal.",
            "metadata.goog",
        ] {
            let url = format!("https://{literal}/");
            assert!(is_always_blocked_url(&url, &no_dns), "{url}");
            assert!(!is_safe_url(&url, &policy, &no_dns))
        }
    }
    #[test]
    fn managed_and_public_settings() {
        let mut policy = UrlPolicy::from_settings(Some(false), Some("yes"), true);
        assert!(!policy.allow_private_urls);
        assert!(policy.add_fake_ip_range("10.0.0.0/8").is_err());
        assert!(policy.add_fake_ip_range("198.18.0.0/14").is_err());
        policy.add_fake_ip_range("198.18.0.0/15").unwrap();
        assert!(is_safe_url("http://198.19.1.1", &policy, &no_dns));
        policy.public_only = true;
        policy.allow_private_urls = true;
        for s in ["http://198.19.1.1", "http://[::1]", "http://10.1.1.1"] {
            assert!(!is_safe_url(s, &policy, &no_dns))
        }
    }
    #[test]
    fn validates_every_answer_and_pins_once() {
        let count = Cell::new(0);
        let resolve = |host: &str, port: u16| {
            assert_eq!((host, port), ("example.test", 443));
            count.set(count.get() + 1);
            let mut ips: Vec<IpAddr> = (1..=10)
                .map(|i| IpAddr::V4(Ipv4Addr::new(8, 8, 8, i)))
                .collect();
            ips.insert(0, ips[0]);
            if count.get() > 1 {
                ips.push(IpAddr::V4(Ipv4Addr::LOCALHOST))
            }
            Ok(ips)
        };
        let policy = UrlPolicy::default();
        let pinned = resolve_http_target("https://Example.test./dir/a", &policy, &resolve).unwrap();
        assert_eq!(pinned.addresses().len(), MAX_SSRF_CONNECT_IPS);
        let mut attempts = 0;
        let addr = pinned
            .connect(|target| {
                attempts += 1;
                if attempts == 1 {
                    Err(())
                } else {
                    Ok(target)
                }
            })
            .unwrap();
        assert_eq!(addr, pinned.addresses()[1]);
        assert_eq!(count.get(), 1);
        assert!(matches!(
            resolve_redirect(&pinned, "../b", &policy, &resolve),
            Err(Blocked::NonPublic)
        ));
        assert_eq!(count.get(), 2);
    }
    #[test]
    fn redirects_fail_closed() {
        let policy = UrlPolicy::default();
        let pinned = resolve_http_target("https://example.test/a/b?c", &policy, &public).unwrap();
        for (location, expected) in [
            ("../x", "https://example.test/x"),
            ("?a=1", "https://example.test/a/b?a=1"),
            ("//other.test/x", "https://other.test/x"),
            ("#x", "https://example.test/a/b?c#x"),
        ] {
            assert_eq!(
                resolve_redirect(&pinned, location, &policy, &public)
                    .unwrap()
                    .url(),
                expected
            )
        }
        for loc in [
            "//[::1]/x",
            "//127.0.0.1",
            "file:///x",
            "javascript:x",
            "///host",
            "//bad@host",
            "//example.test\\bad",
        ] {
            assert!(
                resolve_redirect(&pinned, loc, &policy, &public).is_err(),
                "{loc}"
            )
        }
        let empty = |_: &str, _: u16| Ok(vec![]);
        assert!(!is_safe_url("https://example.test", &policy, &empty));
        let failure = |_: &str, _: u16| Err(Blocked::Resolution);
        assert!(!is_safe_url("https://example.test", &policy, &failure));
    }
}
