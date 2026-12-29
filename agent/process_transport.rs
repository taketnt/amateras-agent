//! Host classification is based on the registered provider's auth type, never URL spelling.
#[derive(Clone, Copy)]
pub struct Transport {
    pub external_process: bool,
    pub local_endpoint: bool,
}
impl Transport {
    pub fn classify(
        url: &str,
        provider: &str,
        is_external: impl FnOnce(&str) -> bool,
        is_local: impl FnOnce(&str) -> bool,
    ) -> Self {
        let external_process = is_external(provider);
        Self {
            external_process,
            local_endpoint: !external_process && !url.is_empty() && is_local(url),
        }
    }
}
pub fn is_local_server(transport: Transport) -> bool {
    transport.local_endpoint && !transport.external_process
}
pub fn waits_like_local(transport: Transport) -> bool {
    transport.external_process || transport.local_endpoint
}
pub fn implicit_non_stream_stale_timeout(
    transport: Transport,
    uses_implicit_default: bool,
    explicit: bool,
    provider_default: Option<f64>,
    request_timeout: f64,
    remaining: Option<f64>,
) -> Option<f64> {
    if transport.external_process {
        if explicit || provider_default.is_some_and(|v| v != 0.) {
            return None;
        }
        if !request_timeout.is_finite() || request_timeout <= 0. {
            return Some(0.);
        }
        return Some(remaining.map_or(request_timeout, |n| n.max(0.).min(request_timeout)));
    }
    if uses_implicit_default && is_local_server(transport) {
        Some(f64::INFINITY)
    } else {
        None
    }
}
#[test]
fn child_is_not_a_probe_target() {
    let p = Transport::classify("process://client", "direct", |_| true, |_| panic!());
    assert!(waits_like_local(p));
    assert!(!is_local_server(p));
    assert_eq!(
        implicit_non_stream_stale_timeout(p, true, false, None, 200., Some(13.)),
        Some(13.)
    );
}
