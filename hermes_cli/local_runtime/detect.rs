use serde_json::Value;
use std::collections::BTreeSet;

pub const DEFAULT_PROBE_PORTS: &[u16] = &[8080];
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedServer {
    pub base_url: String,
    pub build_info: String,
    pub model_path: String,
    pub n_ctx: Option<u64>,
    pub router_mode: bool,
    pub auth_required: bool,
}
/// The host must restrict each approved request to IPv4 loopback without redirects.
pub trait LoopbackProbe {
    fn approved(&self, port: u16, path: &str) -> bool;
    fn local_get(&mut self, port: u16, path: &str, timeout_seconds: u64) -> Option<(u16, Value)>;
}
pub fn probe_port(host: &mut impl LoopbackProbe, port: u16) -> Option<DetectedServer> {
    if port == 0 || !host.approved(port, "/props") {
        return None;
    }
    let (status, props) = host.local_get(port, "/props", 3)?;
    let mut server = DetectedServer {
        base_url: format!("http://127.0.0.1:{port}/v1"),
        build_info: String::new(),
        model_path: String::new(),
        n_ctx: None,
        router_mode: false,
        auth_required: status == 401,
    };
    if status == 401 {
        return Some(server);
    }
    if status != 200 {
        return None;
    }
    server.build_info = props["build_info"]
        .as_str()
        .filter(|s| !s.is_empty())?
        .into();
    server.model_path = props["model_path"].as_str().unwrap_or_default().into();
    server.n_ctx = props["default_generation_settings"]["n_ctx"].as_u64();
    server.router_mode = host.approved(port, "/models")
        && host
            .local_get(port, "/models", 3)
            .is_some_and(|(status, m)| status == 200 && m.get("data").is_some());
    Some(server)
}
pub fn detect_server(host: &mut impl LoopbackProbe, extra_ports: &[u16]) -> Option<DetectedServer> {
    let mut seen = BTreeSet::new();
    DEFAULT_PROBE_PORTS
        .iter()
        .chain(extra_ports)
        .copied()
        .filter(|p| seen.insert(*p))
        .find_map(|p| probe_port(host, p))
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Probe(Vec<u16>);
    impl LoopbackProbe for Probe {
        fn approved(&self, p: u16, _: &str) -> bool {
            p != 999
        }
        fn local_get(&mut self, p: u16, path: &str, _: u64) -> Option<(u16, Value)> {
            self.0.push(p);
            assert_eq!(path, "/props");
            Some((if p == 1234 { 401 } else { 200 }, Value::Null))
        }
    }
    #[test]
    fn unique_and_auth_stops() {
        let mut h = Probe(vec![]);
        assert!(
            detect_server(&mut h, &[8080, 999, 1234, 1000])
                .unwrap()
                .auth_required
        );
        assert_eq!(h.0, [8080, 1234]);
    }
}
