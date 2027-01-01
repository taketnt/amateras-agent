use super::{
    detect::{detect_server, LoopbackProbe},
    recovery::{loopback_port, verified_process, Process, RecoveryHost},
};
use serde_json::Value;
use std::time::Duration;
pub const LLAMACPP_ALIASES: &[&str] = &["llamacpp", "llama.cpp", "llama-cpp"];
pub fn child_query(model_id: &str) -> String {
    let mut out = String::from("model=");
    for b in model_id.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out.push_str("&autoload=false");
    out
}
#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    pub base_url: String,
    pub port: u16,
    pub process: Option<Process>,
}
pub fn state_endpoint(host: &impl RecoveryHost) -> Option<Endpoint> {
    let state = host.state().ok()??;
    let base_url = state["base_url"].as_str()?.to_owned();
    let port = loopback_port(&base_url)?;
    let process = verified_process(host, &state)?;
    Some(Endpoint {
        base_url,
        port,
        process: Some(process),
    })
}
pub fn managed_root(host: &impl RecoveryHost) -> Option<String> {
    Some(format!("http://127.0.0.1:{}", state_endpoint(host)?.port))
}
pub trait RuntimeHost: RecoveryHost + LoopbackProbe {
    /// Validate loopback listener ownership against the process just verified.
    fn managed_query(
        &mut self,
        process: &Process,
        port: u16,
        route: &str,
        timeout_seconds: u64,
    ) -> Option<Value>;
    fn installed(&self, backend: &str) -> bool;
    /// A single-flight local start, only if separately approved. No downloads.
    fn request_boot(&mut self, config: &Value) -> bool;
    fn wait(&mut self, interval: Duration) -> bool;
}
pub fn managed_get_json(
    host: &mut impl RuntimeHost,
    path: &str,
    model: &str,
    timeout_seconds: u64,
) -> Option<Value> {
    if !matches!(path, "/props" | "/slots") {
        return None;
    }
    let endpoint = state_endpoint(host)?;
    let route = format!("{path}?{}", child_query(model));
    if !host.approved(endpoint.port, &route) || state_endpoint(host)? != endpoint {
        return None;
    }
    host.managed_query(
        endpoint.process.as_ref()?,
        endpoint.port,
        &route,
        timeout_seconds,
    )
}
pub fn resolve_llamacpp_endpoint(
    host: &mut impl RuntimeHost,
    config: &Value,
    wait_for_boot: Duration,
) -> Option<Endpoint> {
    if let Some(ep) = state_endpoint(host) {
        return Some(ep);
    }
    let section = &config["local_runtime"];
    let ports: Vec<_> = section["detect_ports"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            p.as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .or_else(|| p.as_str()?.trim().parse::<u16>().ok())
        })
        .collect();
    if let Some(hit) = detect_server(host, &ports).filter(|h| !h.auth_required) {
        return Some(Endpoint {
            port: loopback_port(&hit.base_url)?,
            base_url: hit.base_url,
            process: None,
        });
    }
    if wait_for_boot.is_zero()
        || section["enabled"] != true
        || !host.installed(
            section["backend"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("auto"),
        )
        || !host.request_boot(config)
    {
        return None;
    }
    let mut remaining = wait_for_boot;
    while !remaining.is_zero() {
        if let Some(ep) = state_endpoint(host) {
            return Some(ep);
        }
        let step = remaining.min(Duration::from_millis(250));
        if !host.wait(step) {
            return None;
        }
        remaining -= step;
    }
    state_endpoint(host)
}
crate::native::inputs::fields! {
    @module result_inputs;
    State {
        base_url => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        backend || "auto",
        enabled,
    }
}

crate::native::inputs::checks! {
    Section {
        has_enabled ["enabled"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn query_never_loads_a_child() {
        assert_eq!(
            child_query("a/猫 +&"),
            "model=a/%E7%8C%AB%20%2B%26&autoload=false"
        );
    }
}
