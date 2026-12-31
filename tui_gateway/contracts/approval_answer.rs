use serde_json::{json, Value};
pub fn approval_answer(answer: &Value) -> Result<Value, &'static str> {
    let mut result = json!({});
    if let Some(reason) = answer["reason"].as_str().filter(|s| !s.trim().is_empty()) {
        result["reason"] = reason.into()
    }
    if !answer["include"].is_null() {
        let list = answer["include"].as_array().ok_or("invalid selection")?;
        if list.iter().any(|i| !(i.is_i64() || i.is_u64())) {
            return Err("invalid job number");
        }
        result["include"] = answer["include"].clone()
    }
    Ok(result)
}
pub fn redacted(mut payload: Value, mask: impl Fn(&str) -> String) -> Value {
    fn scrub(v: &mut Value, mask: &impl Fn(&str) -> String) {
        match v {
            Value::String(s) => *s = mask(s),
            Value::Object(m) => m.values_mut().for_each(|v| scrub(v, mask)),
            Value::Array(a) => a.iter_mut().for_each(|v| scrub(v, mask)),
            _ => (),
        }
    }
    for key in [
        "command",
        "description",
        "path",
        "host",
        "label",
        "risk",
        "why",
        "effect",
    ] {
        if let Some(v) = payload.get_mut(key) {
            scrub(v, &mask)
        }
    }
    if let Some(jobs) = payload.get_mut("jobs").and_then(Value::as_array_mut) {
        jobs.retain(Value::is_object);
        for j in jobs {
            for k in ["name", "summary"] {
                if let Some(v) = j.get_mut(k) {
                    scrub(v, &mask)
                }
            }
        }
    }
    payload
}
