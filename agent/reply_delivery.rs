use serde_json::Value;

/// Explicitly bound to a single admitted execution and passed across worker threads.
#[derive(Clone, Copy, Default)]
pub struct ReplyAdmission<'a> {
    pub reply_admission: Option<&'a str>,
}

pub fn reply_held(agent: &Value) -> bool {
    agent["_hold_stream"] == true || agent["_hold_silence_reply"] == true
}
pub fn export_pending_reply(agent: &Value, result: &mut Value) {
    if agent["_hold_silence_reply"] != true {
        return;
    }
    if let Some(fields) = result.as_object_mut() {
        fields.insert("silence_turn_id".into(), agent["_current_turn_id"].clone());
        fields
            .entry("session_id")
            .or_insert_with(|| agent["session_id"].clone());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn silence_only_preserves_explicit_session() {
        let mut result = json!({"session_id":null});
        let mut a = json!({"_hold_stream":true,"_hold_silence_reply":1,"_current_turn_id":"t","session_id":"s"});
        assert!(reply_held(&a));
        export_pending_reply(&a, &mut result);
        assert!(result.get("silence_turn_id").is_none());
        a["_hold_silence_reply"] = json!(true);
        export_pending_reply(&a, &mut result);
        assert_eq!(result, json!({"session_id":null,"silence_turn_id":"t"}));
    }
}
