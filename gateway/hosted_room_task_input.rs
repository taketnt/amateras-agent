use serde_json::{json, Value};
pub const MAX_TASK_INPUT_EVENTS: usize = 128;
pub fn validate_task_input(value: &Value) -> Result<Value, String> {
    if !value.as_object().is_some_and(|m| {
        m.len() == 2 && m.contains_key("watermark") && m.contains_key("event_seqs")
    }) {
        return Err("invalid task input context".into());
    }
    let watermark = value["watermark"]
        .as_u64()
        .ok_or("invalid task input watermark")?;
    let seqs = value["event_seqs"]
        .as_array()
        .filter(|a| (1..=MAX_TASK_INPUT_EVENTS).contains(&a.len()))
        .ok_or("task input context exceeded its bound")?;
    let mut last = watermark;
    for v in seqs {
        last = v
            .as_u64()
            .filter(|n| *n > last && *n <= i64::MAX as u64)
            .ok_or("task input sequences must be increasing after the watermark")?;
    }
    Ok(json!({"watermark":watermark,"event_seqs":seqs}))
}

#[test]
fn task_input_boundaries_and_validation_order() {
    let valid = json!({"watermark":0,"event_seqs":(1..=128).collect::<Vec<_>>()});
    assert_eq!(validate_task_input(&valid).unwrap(), valid);
    let mut v = json!({"watermark":0,"event_seqs":[i64::MAX]});
    assert!(validate_task_input(&v).is_ok());
    for seqs in [
        json!([true]),
        json!([1, 1]),
        json!([2, 1]),
        json!([0]),
        json!([u64::MAX]),
        json!([1.0]),
    ] {
        v["event_seqs"] = seqs;
        assert_eq!(
            validate_task_input(&v).unwrap_err(),
            "task input sequences must be increasing after the watermark"
        );
    }
    v["watermark"] = json!(u64::MAX);
    v["event_seqs"] = json!([]);
    assert_eq!(
        validate_task_input(&v).unwrap_err(),
        "task input context exceeded its bound"
    );
    v["event_seqs"] = json!(vec![1; 129]);
    assert_eq!(
        validate_task_input(&v).unwrap_err(),
        "task input context exceeded its bound"
    );
    v["watermark"] = json!(false);
    assert_eq!(
        validate_task_input(&v).unwrap_err(),
        "invalid task input watermark"
    );
    v["extra"] = json!(true);
    assert_eq!(
        validate_task_input(&v).unwrap_err(),
        "invalid task input context"
    );
}
