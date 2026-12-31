pub fn normalize_custom_pool_name(raw: &str) -> String {
    raw.trim().to_lowercase().replace(' ', "-")
}
pub fn norm_url(raw: &str) -> &str {
    raw.trim().trim_end_matches('/')
}
pub fn serves(address: &str, target: &str) -> bool {
    !norm_url(target).is_empty() && norm_url(address) == norm_url(target)
}

crate::hermes_cli::config::readers! {
    Config {
        credential_pool_strategies,
    }
}
