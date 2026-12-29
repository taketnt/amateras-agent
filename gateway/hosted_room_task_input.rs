use serde_json::{json, Value};
pub const MAX_TASK_INPUT_EVENTS: usize = 128;
pub fn validate_task_input(value: &Value) -> Result<Value, String> {
    if !value.as_object().is_some_and(|m| {
        m.len() == 2 && m.contains_key("watermark") && m.contains_key("event_seqs")
    }) {
        return Err("invalid task input context".into());
    }
    let watermark = value["watermark"]
        .as_i64()
        .filter(|n| *n >= 0)
        .ok_or("invalid task input watermark")?;
    let seqs = value["event_seqs"]
        .as_array()
        .filter(|a| (1..=MAX_TASK_INPUT_EVENTS).contains(&a.len()))
        .ok_or("task input context exceeded its bound")?;
    let mut last = watermark;
    for v in seqs {
        last = v
            .as_i64()
            .filter(|n| *n > last)
            .ok_or("task input sequences must be increasing after the watermark")?;
    }
    Ok(json!({"watermark":watermark,"event_seqs":seqs}))
}
