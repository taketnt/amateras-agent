//! Automatic gateway notices must not trigger another bot's inbound turn.
use serde_json::Value;
pub fn automatic_notices_allowed(source: &Value) -> bool {
    source["is_bot"].as_bool() != Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_real_true_is_a_known_bot() {
        assert!(!automatic_notices_allowed(&json!({"is_bot": true})));
        for source in [
            json!({}),
            json!({"is_bot": false}),
            json!({"is_bot": 1}),
            json!({"is_bot": "true"}),
            json!(null),
        ] {
            assert!(automatic_notices_allowed(&source), "{source}");
        }
    }
}
