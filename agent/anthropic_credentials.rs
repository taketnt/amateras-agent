//! Classify caller-provided values without reading credentials or forwarding tokens.
pub use super::anthropic_endpoints::is_native_anthropic_host;

pub fn is_oauth_token(key: &str) -> bool {
    !["sk-ant-api", "sk-ant-usr", "sk-ant-svc", "sk-ant-admin"]
        .iter()
        .any(|s| key.starts_with(*s))
        && ["sk-ant-", "eyJ", "cc-"]
            .iter()
            .any(|s| key.starts_with(*s))
}
pub fn anthropic_route_is_oauth(url: &str, key: &str, provider: Option<&str>) -> bool {
    (is_native_anthropic_host(url)
        || provider.is_some_and(|p| p.trim().eq_ignore_ascii_case("anthropic")))
        && is_oauth_token(key.trim())
}

/// Only an explicitly provided native inference API key is eligible.
pub fn validate_direct_api_key(url: &str, key: &str) -> Result<(), &'static str> {
    if !is_native_anthropic_host(url) {
        return Err("Native Anthropic endpoint required");
    }
    if !key.starts_with("sk-ant-api")
        || key.len() <= 10
        || !key.bytes().all(|c| c.is_ascii_graphic())
    {
        return Err("Direct Anthropic API key required");
    }
    Ok(())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new(
            "AMATERAS_ANTHROPIC_REFRESH_TIMEOUT_SECONDS",
            InputType::Number,
            Some("20"),
        ),
        Input::new("CLAUDE_CONFIG_DIR", InputType::Text, None),
    ]
};

crate::native::failure::named! {
    KeychainUnreadableError: ["RuntimeError", "Exception"],
}

pub const ORDERED_SPENT_REFRESH_TOKEN_KEYS: &[&str] = &["refreshTokenExpiresAt"];
