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

#[test]
fn later_headers_replace_spelling_and_null_does_not_erase() {
    use serde_json::json;
    let layers = [
        json!({"authorization":"first","X-Key":"old","n":2}),
        Value::Null,
        json!({"AUTHORIZATION":"second","x-key":true,"n":null}),
    ];
    assert_eq!(
        merge_headers_ci(&layers),
        json!({"Authorization":"second","x-key":"True","n":"2"})
    );
}
