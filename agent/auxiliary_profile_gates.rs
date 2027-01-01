//! Merge explicit provider projections without enabling disabled reasoning.
use serde_json::Value;

pub const PROFILE_REASONING_KEYS: &[&str] = &[
    "reasoning",
    "reasoning_effort",
    "thinking",
    "thinking_config",
    "thinkingconfig",
    "thinking_budget",
    "thinkingbudget",
    "enable_thinking",
    "think",
    "verbosity",
];

fn reasoning_key(k: &str) -> bool {
    PROFILE_REASONING_KEYS.contains(&k.trim().to_ascii_lowercase().as_str())
}

pub fn contains_profile_reasoning_fields(value: &Value) -> bool {
    value.as_object().is_some_and(|m| {
        m.iter()
            .any(|(k, v)| reasoning_key(k) || contains_profile_reasoning_fields(v))
    })
}

pub fn profile_forwards_max_tokens(profile: Option<&Value>) -> bool {
    profile.is_some_and(|p| p["forwards_max_tokens"] == true)
}

pub fn resolve_aux_extra_body_reasoning(
    extra_body: &Value,
    projection_body: &Value,
    projection_reasoning_extra: &Value,
    projection_top_level: &Value,
    projection_handles_reasoning: bool,
    reasoning_config: &Value,
    caller_disabled: bool,
) -> Value {
    let mut merged = extra_body.as_object().cloned().unwrap_or_default();
    let disabled = caller_disabled || reasoning_config["enabled"] == false;
    let emits = [
        projection_body,
        projection_reasoning_extra,
        projection_top_level,
    ]
    .into_iter()
    .any(contains_profile_reasoning_fields)
        || (!projection_handles_reasoning && reasoning_config.is_object());
    if disabled {
        merged.retain(|k, _| !reasoning_key(k));
    } else if !reasoning_config.is_null() && emits {
        merged.retain(|k, _| !reasoning_key(k) || k.trim().eq_ignore_ascii_case("reasoning"));
    }
    let overrides: Vec<_> = merged
        .iter()
        .filter(|(k, _)| reasoning_key(k) && !k.trim().eq_ignore_ascii_case("reasoning"))
        .map(|(k, v)| (k.to_owned(), v.clone()))
        .collect();
    for projection in [projection_body, projection_reasoning_extra] {
        if let Some(fields) = projection.as_object() {
            merged.extend(fields.clone());
        }
    }
    merged.extend(overrides);
    Value::Object(merged)
}

#[test]
fn projection_preserves_disable_controls_and_vendor_overrides() {
    use serde_json::json;
    let caller = json!({" Think ":true,"reasoning":{"effort":"high"},"other":1});
    let off = json!({"thinking":{"type":"disabled"}});
    assert_eq!(
        resolve_aux_extra_body_reasoning(
            &caller,
            &off,
            &Value::Null,
            &Value::Null,
            true,
            &json!({"enabled":false}),
            false
        ),
        json!({"other":1,"thinking":{"type":"disabled"}})
    );
    assert_eq!(
        resolve_aux_extra_body_reasoning(
            &caller,
            &json!({" Think ":false}),
            &Value::Null,
            &Value::Null,
            true,
            &Value::Null,
            false
        ),
        caller
    );
    assert!(contains_profile_reasoning_fields(
        &json!({"vendor":{"ThinkingBudget":10}})
    ));
    assert!(!contains_profile_reasoning_fields(
        &json!([{"thinking":true}])
    ));
    assert!(!profile_forwards_max_tokens(None));
    assert!(profile_forwards_max_tokens(Some(
        &json!({"forwards_max_tokens":true})
    )));
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        enabled,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ReasoningConfig {
        enabled,
    }
}

crate::native::inputs::checks! {
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
}
