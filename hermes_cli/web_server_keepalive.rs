use serde_json::Value;
use std::net::IpAddr;
fn setting(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Bool(false) | Value::Null) => None,
        Some(v) => match v.as_f64().or_else(|| v.as_str()?.parse().ok()) {
            Some(0.0) => None,
            Some(n) if n.is_finite() && n > 0.0 => Some(n),
            _ => Some(20.0),
        },
        None => Some(20.0),
    }
}
pub fn listener_ws_ping(host: IpAddr, cfg: &Value) -> Option<(f64, f64)> {
    if host.is_loopback() {
        return None;
    }
    Some((
        setting(cfg.get("ws_ping_interval"))?,
        setting(cfg.get("ws_ping_timeout"))?,
    ))
}
pub fn ws_ping_strikes(ping: Option<(f64, f64)>) -> usize {
    if ping.is_some_and(|(i, t)| i + 2.0 * t <= 100.0) {
        2
    } else {
        1
    }
}

pub const ORDERED_KEEPALIVE_HOOKS: &[&str] =
    &["send_keepalive_ping", "keepalive_timeout", "handle_pong"];
