//! Preserve individual answers already received when a batch ends.
use serde_json::{json, Map, Value};
pub const OUTCOMES: [&str; 3] = ["submitted", "timed_out", "cancelled"];

pub fn settle_batch(
    locked: &Map<String, Value>,
    frame: Option<&Value>,
    ended: Option<&str>,
) -> Value {
    if let Some(reason) = ended {
        let outcome = if OUTCOMES.contains(&reason) {
            reason
        } else {
            "cancelled"
        };
        return json!({"answers":locked,"outcome":outcome});
    }
    if let Some(frame) = frame.filter(|v| v["answers"].is_object()) {
        let mut result = frame.clone();
        let mut answers = locked.clone();
        if let Some(items) = frame["answers"].as_object() {
            answers.extend(items.clone());
        }
        result["answers"] = Value::Object(answers);
        if !frame["outcome"]
            .as_str()
            .is_some_and(|o| OUTCOMES.contains(&o))
        {
            result["outcome"] = json!("submitted");
        }
        return result;
    }
    json!({"answers":locked,"outcome":"cancelled"})
}

#[test]
fn settle_merges_answers_and_prioritizes_external_end() {
    let locked = json!({"a":1,"b":2});
    let locked = locked.as_object().unwrap();
    let frame = json!({"answers":{"b":3},"outcome":"unexpected","extra":true});
    assert_eq!(
        settle_batch(locked, Some(&frame), None),
        json!({"answers":{"a":1,"b":3},"outcome":"submitted","extra":true})
    );
    for outcome in OUTCOMES {
        let result = json!({"answers":locked,"outcome":outcome});
        assert_eq!(settle_batch(locked, Some(&frame), Some(outcome)), result);
        assert_eq!(settle_batch(locked, Some(&result), None), result);
    }
    for result in [
        settle_batch(locked, None, None),
        settle_batch(locked, Some(&frame), Some("unknown")),
        settle_batch(locked, Some(&json!({"answers":[]})), None),
    ] {
        assert_eq!(result, json!({"answers":locked,"outcome":"cancelled"}));
    }
}
