//! Append completed transcript rows without dispatching their tool calls.
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

fn iterations(value: &Value) -> u64 {
    match value {
        Value::Bool(b) => u64::from(*b),
        Value::Number(n) => n
            .as_u64()
            .unwrap_or_else(|| n.as_f64().unwrap_or_default() as u64),
        Value::String(s) => s.trim().parse().unwrap_or_default(),
        _ => 0,
    }
}

pub fn splice_provider_projection(
    response: &Value,
    messages: &mut Vec<Value>,
    iters_since_skill: &mut u64,
    turn_token: Option<&str>,
) -> usize {
    let start = messages.len();
    for row in response["hermes_projected_messages"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(mut fields) = row.as_object().cloned() else {
            continue;
        };
        if fields.get("timestamp").is_none_or(Value::is_null) {
            fields.insert(
                "timestamp".into(),
                json!(SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs_f64()),
            );
        }
        if let Some(token) = turn_token.filter(|s| !s.is_empty()) {
            fields.entry("_turn_token").or_insert_with(|| json!(token));
        }
        messages.push(Value::Object(fields));
    }
    *iters_since_skill =
        iters_since_skill.saturating_add(iterations(&response["hermes_provider_tool_iterations"]));
    messages.len() - start
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn append_preserves_provenance_and_counts_iterations_separately() {
        let mut rows = vec![json!({"role":"user"})];
        let mut count = 2;
        let data = json!({"hermes_projected_messages":[null,{"timestamp":0,"_turn_token":"earlier"},{"role":"tool"}],
                         "hermes_provider_tool_iterations":" 3 "});
        assert_eq!(
            splice_provider_projection(&data, &mut rows, &mut count, Some("new")),
            2
        );
        assert_eq!(rows[1], data["hermes_projected_messages"][1]);
        assert_eq!(rows[2]["_turn_token"], "new");
        assert!(rows[2]["timestamp"].is_number());
        assert_eq!(
            splice_provider_projection(
                &json!({"hermes_provider_tool_iterations":-7}),
                &mut rows,
                &mut count,
                None
            ),
            0
        );
        assert_eq!(count, 5);
    }
}
