use serde_json::Value;

pub(super) fn depth_limit(_: &Value) -> Value {
    Value::String("[redacted]".into())
}
