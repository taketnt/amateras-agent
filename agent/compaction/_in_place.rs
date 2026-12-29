use serde_json::Value;
use std::sync::Once;

static DEPRECATION: Once = Once::new();
pub const IN_PLACE_DEPRECATION_WARNING:&str="compression.in_place: false is deprecated and ignored; compaction now always runs in-place. Remove compression.in_place from config.yaml to silence this warning.";

pub fn in_place_compaction(config: &Value) -> bool {
    let enabled = match &config["in_place"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    };
    if !enabled {
        DEPRECATION.call_once(|| eprintln!("{IN_PLACE_DEPRECATION_WARNING}"));
    }
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn deprecated_switch_never_rotates_a_session() {
        for v in [
            serde_json::json!({}),
            serde_json::json!({"in_place":false}),
            serde_json::json!({"in_place":"off"}),
        ] {
            assert!(super::in_place_compaction(&v));
        }
    }
}
