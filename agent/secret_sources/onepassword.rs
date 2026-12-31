use super::base::{valid_name, Values};
use serde_json::Value;
pub fn references(config: &Value) -> (Values, usize) {
    let mut entries = Values::new();
    let mut skipped = 0;
    for (name, value) in config.as_object().into_iter().flatten() {
        let raw = value.as_str().unwrap_or_default().trim();
        if valid_name(name)
            && raw.starts_with("op://")
            && raw.len() > 5
            && !raw.chars().any(char::is_control)
        {
            entries.insert(name.clone(), raw.into());
        } else {
            skipped += 1
        }
    }
    (entries, skipped)
}
pub fn bootstrap_names(env: &Values) -> Vec<&str> {
    env.keys()
        .map(String::as_str)
        .filter(|k| *k == "OP_SERVICE_ACCOUNT_TOKEN" || k.starts_with("OP_SESSION_"))
        .collect()
}

crate::hermes_cli::config::readers! {
    Cfg {
        env,
        binary_path,
        account,
        cache_ttl_seconds => 300,
    }
}
