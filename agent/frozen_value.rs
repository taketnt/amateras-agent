use serde_json::Value;
/// An immutable, type-tagged cache key over the supported JSON value domain.
#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub enum Frozen {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    List(Vec<Frozen>),
    Map(Vec<(String, Frozen)>),
}
pub fn freeze(value: &Value) -> Frozen {
    match value {
        Value::Null => Frozen::Null,
        Value::Bool(v) => Frozen::Bool(*v),
        Value::Number(v) => Frozen::Number(v.to_string()),
        Value::String(s) => Frozen::Text(s.clone()),
        Value::Array(a) => Frozen::List(a.iter().map(freeze).collect()),
        Value::Object(m) => Frozen::Map(m.iter().map(|(k, v)| (k.clone(), freeze(v))).collect()),
    }
}
pub fn copy_value(value: &Value) -> Value {
    value.clone()
}

crate::native::failure::named! {
    Unfreezable: ["TypeError", "Exception"],
}
