//! Gateway listener address selection for a separately hosted Web client.
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
pub const DEFAULT_HOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
pub const DEFAULT_PORT: u16 = 9120;
pub fn configured_port(v: &Value) -> Option<u16> {
    let n = match v {
        Value::String(s) if s.bytes().all(|c| c.is_ascii_digit()) => {
            s.trim_start_matches('0').parse().ok()?
        }
        _ => u16::try_from(v.as_u64()?).ok()?,
    };
    (n != 0).then_some(n)
}
pub fn specific_address(ip: IpAddr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    match ip {
        IpAddr::V4(addr) => matches!(addr.octets()[0], 1..=223),
        IpAddr::V6(addr) => {
            addr.to_ipv4_mapped().is_none()
                && !addr.is_unicast_link_local()
                && matches!(addr.segments()[0],0x2000..=0x3fff|0xfc00..=0xfdff)
        }
    }
}
pub fn loopback_companion(host: IpAddr) -> Option<IpAddr> {
    specific_address(host).then_some(if host.is_ipv6() {
        IpAddr::V6(Ipv6Addr::LOCALHOST)
    } else {
        DEFAULT_HOST
    })
}
pub fn dial_host(host: IpAddr) -> IpAddr {
    if host.is_loopback() {
        host
    } else if host.is_ipv6() {
        IpAddr::V6(Ipv6Addr::LOCALHOST)
    } else {
        DEFAULT_HOST
    }
}
pub fn dial_origin(host: IpAddr, port: u16) -> String {
    format!("http://{}", SocketAddr::new(dial_host(host), port))
}
pub fn bind_origin(host: IpAddr, port: u16) -> Option<String> {
    specific_address(host).then(|| format!("http://{}", SocketAddr::new(host, port)))
}
pub fn configured_address(block: &Value) -> Result<SocketAddr, &'static str> {
    let ip = match block.get("host") {
        None => DEFAULT_HOST,
        Some(value) => {
            let raw = value.as_str().ok_or("invalid webapp.host")?.trim();
            if raw.eq_ignore_ascii_case("localhost") {
                DEFAULT_HOST
            } else if let Some(addr) = raw.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
                IpAddr::V6(addr.parse().map_err(|_| "invalid IPv6 host")?)
            } else {
                raw.parse().map_err(|_| "invalid webapp.host")?
            }
        }
    };
    if !(ip.is_loopback() || ip.is_unspecified() || specific_address(ip)) {
        return Err("unsupported listener address");
    }
    let port = match block.get("port") {
        None => DEFAULT_PORT,
        Some(v) => configured_port(v).ok_or("invalid webapp.port")?,
    };
    Ok(SocketAddr::new(ip, port))
}

/// The listener supplies the externally visible origin when running behind a trusted proxy.
pub fn application(
    address: SocketAddr,
    public_url: Option<&str>,
    max_body: usize,
) -> Result<crate::hermes_cli::web_server_app::App, u16> {
    use crate::hermes_cli::{web_server_app::App, webapp_access};
    if let Some(raw) = public_url {
        let url = webapp_access::public_url(raw).ok_or(400u16)?;
        let (host, prefix) = url[8..].split_once('/').unwrap_or((&url[8..], ""));
        return App::new(&format!("https://{host}"), prefix, max_body, "webapp");
    }
    let origin = if address.ip().is_unspecified() {
        dial_origin(address.ip(), address.port())
    } else {
        format!("http://{address}")
    };
    App::new(&origin, "", max_body, "webapp")
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct WebappMount {
        dist: std::path::PathBuf,
        home: std::path::PathBuf,
        public_url: Option<String> => "",
        isolate_listener: bool => false,
    }
}

crate::native::failure::named! {
    ListenAddressError: ["ValueError", "Exception"],
    BrowserCredentialError: ["OSError", "Exception"],
}

crate::native::inputs::fields! {
    Params {
        pool,
        profile,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        enabled => false,
        isolate_listener => false,
        public_url,
    }
    Data {
        ct,
        pid,
    }
}

crate::native::inputs::required! {
    Status {
        reason,
        state,
        url,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Document {
        webapp,
    }
}

crate::native::inputs::assign! {
    Status {
        set_bind_host ["bind_host"],
        set_multi_account_sign_in ["multi_account_sign_in"],
        set_pool_claim ["pool_claim"] => true,
    }
}

crate::native::inputs::checks! {
    Params {
        pool_is_true ["pool"] eq => true,
    }
}
