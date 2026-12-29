//! Compatibility response for callers still running an older updater.
use serde_json::{json, Value};

pub fn get_code_identity(_refresh: bool) -> Value {
    json!({"sha": null, "short_sha": null, "version": null, "source": "unknown"})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshing_never_certifies_an_old_process() {
        assert_eq!(get_code_identity(true), get_code_identity(false));
        assert_eq!(get_code_identity(true)["source"], "unknown");
        assert!(get_code_identity(true)["sha"].is_null());
    }
}
