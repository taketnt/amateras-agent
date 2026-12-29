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
