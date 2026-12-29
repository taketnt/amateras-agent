//! Later layers override earlier keys case-insensitively.
use serde_json::{Map, Value};
pub fn merge_headers_ci(layers: &[Value]) -> Value {
    let mut out: Map<String, Value> = Map::new();
    for layer in layers.iter().filter_map(Value::as_object) {
        for (key, v) in layer {
            if v.is_null() {
                continue;
            }
            let lower = key.to_lowercase();
            out.retain(|k, _| k.to_lowercase() != lower);
            let name = if lower == "authorization" {
                "Authorization".into()
            } else {
                key.clone()
            };
            let s = match v {
                Value::String(s) => s.clone(),
                Value::Bool(true) => "True".into(),
                Value::Bool(false) => "False".into(),
                _ => v.to_string(),
            };
            out.insert(name, Value::String(s));
        }
    }
    Value::Object(out)
}
