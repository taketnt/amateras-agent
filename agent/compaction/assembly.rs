use serde_json::Value;

pub fn fresh_compaction_message_copy(message: &Value) -> Value {
    let mut row = message.clone();
    if let Some(m) = row.as_object_mut() {
        m.remove("_db_persisted");
    }
    row
}

pub fn template_visible_role(message: &Value) -> Option<&str> {
    let role = message["role"].as_str()?;
    let calls = &message["tool_calls"];
    let tool_call = match calls {
        Value::Array(items) => !items.is_empty(),
        Value::Object(obj) => !obj.is_empty(),
        Value::String(s) => !s.is_empty(),
        Value::Bool(v) => *v,
        Value::Null => false,
        Value::Number(n) => n.as_f64() != Some(0.),
    };
    if role == "tool" || role == "assistant" && tool_call {
        None
    } else {
        Some(role)
    }
}

pub fn last_template_visible_role(rows: &[Value]) -> Option<&str> {
    rows.iter().rev().find_map(template_visible_role)
}

crate::native::records::record! {
    pub struct TurnRequests {
        ask: std::collections::BTreeMap<String, serde_json::Value>,
        units: Vec<String>,
        sources: Vec<std::collections::BTreeMap<String, serde_json::Value>>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn skip_tool_exchange_without_mutating_history() {
        let rows = [
            json!({"role":"user","_db_persisted":true}),
            json!({"role":"assistant","tool_calls":[{}]}),
            json!({"role":"tool"}),
        ];
        assert_eq!(last_template_visible_role(&rows), Some("user"));
        assert!(fresh_compaction_message_copy(&rows[0])
            .get("_db_persisted")
            .is_none());
        assert_eq!(rows[0]["_db_persisted"], true);
    }
}
