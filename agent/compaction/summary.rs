use super::conversation_compression_archive::PERSISTED;
use serde_json::Value;

pub fn is_hygiene_preagent_only_cooldown(error: Option<&str>) -> bool {
    let s = error.unwrap_or_default().trim().to_ascii_lowercase();
    s.contains("session hygiene compression timed out")
        || s.contains("hygiene compression deferred: turn-hold budget expired")
}
pub fn next_timeout_cooldown(counter: &mut usize) -> u64 {
    *counter = counter.saturating_add(1);
    [60, 300, 900][(*counter).min(3) - 1]
}
pub fn strip_persistence_markers(rows: &mut [Value]) {
    for obj in rows.iter_mut().filter_map(Value::as_object_mut) {
        obj.remove(PERSISTED);
    }
}
pub fn stamp_db_persisted_markers(rows: &mut [Value]) {
    for obj in rows.iter_mut().filter_map(Value::as_object_mut) {
        obj.insert(PERSISTED.into(), Value::Bool(true));
    }
}
pub fn response_finish_reason(response: &Value) -> String {
    response["choices"][0]["finish_reason"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}
pub fn response_refusal_text(response: &Value) -> &str {
    let refusal = &response["choices"][0]["message"]["refusal"];
    refusal
        .as_str()
        .or_else(|| {
            ["message", "reason", "text"]
                .iter()
                .filter_map(|k| refusal[*k].as_str())
                .find(|s| !s.is_empty())
        })
        .unwrap_or_default()
        .trim()
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn failure_delays_saturate() {
        let mut n = 0;
        assert_eq!(
            [(); 4].map(|_| next_timeout_cooldown(&mut n)),
            [60, 300, 900, 900]
        );
        assert_eq!(n, 4);
    }
    #[test]
    fn durable_only_after_commit() {
        let mut rows = [json!({"text":"hello"}), Value::Null];
        stamp_db_persisted_markers(&mut rows);
        assert_eq!(rows[0][PERSISTED], true);
        strip_persistence_markers(&mut rows);
        assert_eq!(rows, [json!({"text":"hello"}), Value::Null]);
    }
    #[test]
    fn read_explicit_refusal() {
        let r = json!({"choices":[{"message":{"refusal":{"message":"","reason":" refused "}},"finish_reason":"LENGTH"}]});
        assert_eq!(response_finish_reason(&r), "length");
        assert_eq!(response_refusal_text(&r), "refused");
        assert_eq!(response_refusal_text(&Value::Null), "");
    }
}
