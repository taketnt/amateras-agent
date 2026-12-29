use serde_json::Value;
pub const PLUGIN_NAME: &str = "amateras-session-reset-policy";
pub fn retired_reset_policy(config: &Value) -> Option<(&'static str, String)> {
    for (path, block) in [
        ("session_reset", &config["session_reset"]),
        ("gateway.session_reset", &config["gateway"]["session_reset"]),
    ] {
        if let Some(mode) = block["mode"]
            .as_str()
            .map(|s| s.trim().to_ascii_lowercase())
        {
            if matches!(mode.as_str(), "idle" | "daily" | "both") {
                return Some((path, mode));
            }
        }
    }
    None
}
pub fn reset_plugin_enabled(discover: impl FnOnce() -> Vec<Value>) -> bool {
    discover()
        .iter()
        .any(|p| p["name"] == PLUGIN_NAME && p["enabled"] == true)
}
pub fn format_notice(path: &str, mode: &str) -> String {
    let hint = if path == "session_reset" {
        ""
    } else {
        " (move the block to top-level session_reset first)"
    };
    format!("{path}.mode: {mode} is no longer applied: gateway conversations reset only on /new or /reset. To keep idle/daily resets, run `amateras plugins install {PLUGIN_NAME}`{hint}.")
}
#[test]
fn gateway_fallback() {
    let cfg = serde_json::json!({"session_reset":{"mode":"none"},"gateway":{"session_reset":{"mode":" BOTH "}}});
    assert_eq!(
        retired_reset_policy(&cfg),
        Some(("gateway.session_reset", "both".into()))
    );
    assert!(!reset_plugin_enabled(Vec::new));
}
