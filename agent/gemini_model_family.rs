use super::reasoning_effort::bare_gemini_model_id;
use serde_json::{json, Value};
pub const GEMINI_DEFAULT_MAX_OUTPUT_TOKENS: i64 = 65535;
pub fn gemini_version(model: &str) -> (u32, u32) {
    let bare = bare_gemini_model_id(model).to_ascii_lowercase();
    if bare.starts_with("gemini-helium") {
        return (4, 0);
    }
    let Some(s) = bare.strip_prefix("gemini-") else {
        return (0, 0);
    };
    let major = s.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("");
    if major.is_empty() {
        return (0, 0);
    }
    let minor = s[major.len()..]
        .strip_prefix('.')
        .unwrap_or("")
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap_or("");
    (
        major.parse().unwrap_or_default(),
        minor.parse().unwrap_or_default(),
    )
}
pub fn gemini_requires_tool_call_ids(model: &str) -> bool {
    gemini_version(model) >= (3, 0)
}
pub fn gemini_sampling_deprecated(model: &str) -> bool {
    gemini_version(model) >= (3, 6)
}
pub fn gemini_uses_thinking_level(model: &str) -> bool {
    let m = bare_gemini_model_id(model).to_ascii_lowercase();
    (m.starts_with("gemini-") && m.ends_with("-latest")) || gemini_version(&m) >= (3, 0)
}
fn translate(raw: &Value, snake: bool) -> Option<Value> {
    let mut out = json!({});
    for (key, alias) in [
        ("includeThoughts", "include_thoughts"),
        ("thinkingLevel", "thinking_level"),
        ("thinkingBudget", "thinking_budget"),
    ] {
        let value = if snake {
            &raw[key]
        } else {
            raw.get(key).unwrap_or(&raw[alias])
        };
        let field = if snake { alias } else { key };
        match key {
            "includeThoughts" if value.is_boolean() => out[field] = value.clone(),
            "thinkingLevel" => {
                if let Some(level) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    out[field] = json!(level.to_lowercase());
                }
            }
            "thinkingBudget" => {
                if let Some(b) = value.as_bool() {
                    out[field] = json!(i64::from(b));
                } else if value.is_i64() || value.is_u64() {
                    out[field] = value.clone();
                } else if let Some(n) = value.as_f64() {
                    out[field] = json!(n as i64);
                }
            }
            _ => {}
        }
    }
    (out != json!({})).then_some(out)
}
pub fn normalize_gemini_thinking_config(raw: &Value) -> Option<Value> {
    translate(raw, false)
}
pub fn snake_case_gemini_thinking_config(raw: &Value) -> Option<Value> {
    translate(raw, true)
}
pub fn thinking_requests_output_headroom(raw: &Value) -> bool {
    normalize_gemini_thinking_config(raw).is_some_and(|v| {
        v["includeThoughts"] != false
            && (v["thinkingBudget"].as_i64().is_none_or(|n| n > 0)
                || v.get("thinkingLevel").is_some())
    })
}
pub fn effective_gemini_max_output_tokens(requested: i64, config: &Value) -> i64 {
    if requested <= 0 || thinking_requests_output_headroom(config) {
        requested.max(GEMINI_DEFAULT_MAX_OUTPUT_TOKENS)
    } else {
        requested
    }
}
pub fn build_gemini_thinking_config(model: &str, reasoning: &Value) -> Option<Value> {
    let name = bare_gemini_model_id(model).to_ascii_lowercase();
    if !reasoning.is_object() || !name.starts_with("gemini") {
        return None;
    }
    let effort = reasoning["effort"]
        .as_str()
        .unwrap_or("medium")
        .trim()
        .to_ascii_lowercase();
    let disabled = reasoning["enabled"] == false || effort == "none";
    let high = matches!(
        effort.as_str(),
        "high" | "xhigh" | "max" | "ultra" | "persistent"
    );
    let mut out = json!({"includeThoughts":!disabled});
    if gemini_version(&name) >= (4, 0) {
        let minimal = name.starts_with("gemini-helium") || name.starts_with("gemini-4-helium");
        let level = if disabled || effort == "minimal" {
            if minimal {
                "minimal"
            } else {
                "low"
            }
        } else if high {
            "high"
        } else if effort == "low" {
            "low"
        } else {
            "medium"
        };
        out["thinkingLevel"] = json!(level);
    } else if name.starts_with("gemini-2.5-") {
        if disabled {
            out["thinkingBudget"] = json!(0);
        }
    } else if gemini_uses_thinking_level(&name) {
        let level = if disabled {
            "low"
        } else if high {
            "high"
        } else if name.contains("pro") || matches!(effort.as_str(), "minimal" | "low") {
            "low"
        } else {
            "medium"
        };
        out["thinkingLevel"] = json!(level);
    }
    Some(out)
}

#[test]
fn thinking_wire_keys_and_output_budget() {
    let raw = json!({"thinking_level":" HIGH ","thinking_budget":2.9,"include_thoughts":true});
    assert_eq!(snake_case_gemini_thinking_config(&raw), None);
    let normalized = normalize_gemini_thinking_config(&raw).unwrap();
    assert_eq!(
        normalized,
        json!({"thinkingLevel":"high","thinkingBudget":2,"includeThoughts":true})
    );
    assert_eq!(
        snake_case_gemini_thinking_config(&normalized),
        Some(json!({"thinking_level":"high","thinking_budget":2,"include_thoughts":true}))
    );
    assert_eq!(
        normalize_gemini_thinking_config(&json!({"thinkingBudget":false})),
        Some(json!({"thinkingBudget":0}))
    );
    assert_eq!(effective_gemini_max_output_tokens(8, &normalized), 65535);
    assert_eq!(
        effective_gemini_max_output_tokens(8, &json!({"thinkingBudget":0})),
        8
    );
    assert_eq!(
        effective_gemini_max_output_tokens(70000, &normalized),
        70000
    );
}

#[test]
fn version_and_thinking_levels() {
    assert_eq!(gemini_version("google/gemini-3.8-flash"), (3, 8));
    assert!(gemini_requires_tool_call_ids("gemini-3"));
    assert!(!gemini_requires_tool_call_ids("gemini-2.5-pro"));
    assert!(!gemini_sampling_deprecated("gemini-3.5"));
    assert!(gemini_sampling_deprecated("gemini-3.6"));
    assert!(gemini_uses_thinking_level("gemini-flash-latest"));
    assert_eq!(gemini_version("gemini-exp-1206"), (0, 0));
    for (model, effort, level) in [
        ("gemini-helium", "none", "minimal"),
        ("gemini-4-argon", "minimal", "low"),
        ("gemini-3-pro", "medium", "low"),
        ("gemini-3-flash", "max", "high"),
        ("gemini-3-flash", "other", "medium"),
    ] {
        assert_eq!(
            build_gemini_thinking_config(model, &json!({"effort":effort})),
            Some(json!({"thinkingLevel":level,"includeThoughts":effort!="none"}))
        );
    }
    assert_eq!(
        build_gemini_thinking_config("gemini-2.5-pro", &json!({"enabled":false})),
        Some(json!({"thinkingBudget":0,"includeThoughts":false}))
    );
    assert_eq!(build_gemini_thinking_config("other", &json!({})), None);
}
