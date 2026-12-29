#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeoutPhase {
    Connect,
    Read,
}

/// Explicit cause type names, outermost first. Unrelated exception context is excluded.
pub fn timeout_phase(causes: &[&str]) -> Option<TimeoutPhase> {
    let mut phase = None;
    for &name in causes {
        match name {
            "ConnectTimeout" | "ConnectTimeoutError" => return Some(TimeoutPhase::Connect),
            "PoolTimeout" | "WriteTimeout" => return None,
            "ReadTimeout" | "TimeoutException" | "ReadTimeoutError" | "APITimeoutError" => {
                phase = Some(TimeoutPhase::Read)
            }
            _ => break,
        }
    }
    phase
}
pub fn summarize_timeout_error(causes: &[&str], provider: Option<&str>) -> Option<String> {
    match timeout_phase(causes)? {
        TimeoutPhase::Connect => Some("Connection to the provider timed out before it was established (check the base_url and network path)".into()),
        TimeoutPhase::Read => {
            let key = provider.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("<provider>");
            Some(format!("Request timed out waiting for the provider to respond (if the model needs longer, raise providers.{key}.request_timeout_seconds in config.yaml)"))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport_causes_override_only_their_wrapper() {
        assert_eq!(
            timeout_phase(&["APITimeoutError", "ConnectTimeout"]),
            Some(TimeoutPhase::Connect)
        );
        assert_eq!(timeout_phase(&["ReadTimeout", "PoolTimeout"]), None);
        assert_eq!(timeout_phase(&["HTTPError", "ReadTimeout"]), None);
        assert_eq!(
            timeout_phase(&["APITimeoutError", "Unknown", "ConnectTimeout"]),
            Some(TimeoutPhase::Read)
        );
        assert!(summarize_timeout_error(&["ReadTimeoutError"], Some("  "))
            .unwrap()
            .contains("providers.<provider>."));
    }
}
