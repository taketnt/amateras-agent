use super::reasoning_timeouts::get_reasoning_stale_timeout_floor;
use crate::amateras_constants::get_amateras_home;

const TRANSPORT_SIGNS: &[&str] = &[
    "broken pipe",
    "errno 32",
    "remote protocol",
    "connection reset",
    "connection lost",
    "peer closed",
    "server disconnected",
];

/// Caller checks that no HTTP status or content token has been received.
pub fn is_thinking_timeout(reason: &str, model: &str, error_msg: &str) -> bool {
    if reason != "timeout" || get_reasoning_stale_timeout_floor(model).is_none() {
        return false;
    }
    let message = error_msg.to_lowercase();
    TRANSPORT_SIGNS.iter().any(|&s| message.contains(s))
}

pub fn build_thinking_timeout_guidance(
    provider: &str,
    model: &str,
    model_label: Option<&str>,
) -> String {
    let label = model_label.filter(|s| !s.is_empty()).unwrap_or(model);
    let home = get_amateras_home().unwrap_or_else(|_| "~/.amateras".into());
    let path = home.join("config.yaml");
    format!("{label} was thinking for so long that the connection timed out before it wrote anything (common for reasoning models behind cloud gateways such as NVIDIA NIM, OpenAI, Anthropic, DeepSeek). Easiest fixes: `/reasoning low`, or switch to a faster model with /model. Advanced: set `providers.{provider}.models.{model}.stale_timeout_seconds: 900` in `{}` to allow a longer wait.", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_three_signals_required() {
        assert!(is_thinking_timeout(
            "timeout",
            "demo/o3-mini",
            "Broken Pipe"
        ));
        assert!(!is_thinking_timeout("timeout", "chat", "Broken Pipe"));
        assert!(!is_thinking_timeout("timeout", "o3", "too long"));
        assert!(!is_thinking_timeout("network", "o3", "Broken Pipe"));
        let hint = build_thinking_timeout_guidance("demo", "o3", Some("Model"));
        assert!(hint.starts_with("Model was "));
        assert!(hint.contains("providers.demo.models.o3.stale_timeout_seconds: 900"));
    }
}
