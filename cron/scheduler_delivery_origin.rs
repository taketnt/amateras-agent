//! Preserve origin scope on both text and attachment deliveries.
use serde_json::{Map, Value};
pub fn stamp_origin_discriminators(
    origin_target: bool,
    origin: &Value,
    is_relay: bool,
    origin_user_id: Option<&str>,
    route: &mut Map<String, Value>,
    media: &mut Map<String, Value>,
) {
    let scope = match &origin["scope_id"] {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) if n.as_f64() != Some(0.0) => Some(n.to_string()),
        _ => None,
    };
    for (key, value) in [
        ("scope_id", scope.as_deref().filter(|_| origin_target)),
        ("user_id", origin_user_id.filter(|_| is_relay)),
    ] {
        if let Some(v) = value.filter(|s| !s.is_empty()) {
            for map in [&mut *route, &mut *media] {
                map.entry(key)
                    .or_insert_with(|| Value::String(v.to_owned()));
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn preserves_existing_route() {
        let mut r = Map::new();
        r.insert("scope_id".into(), json!("old"));
        let mut m = Map::new();
        stamp_origin_discriminators(
            true,
            &json!({"scope_id":5}),
            true,
            Some("u"),
            &mut r,
            &mut m,
        );
        assert_eq!(r["scope_id"], "old");
        assert_eq!(m["scope_id"], "5");
        assert_eq!(m["user_id"], r["user_id"]);
    }
}
