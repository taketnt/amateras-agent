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
        let value = raw.get(key).unwrap_or(&raw[alias]);
        let field = if snake { alias } else { key };
        match key {
            "includeThoughts" if value.is_boolean() => out[field] = value.clone(),
            "thinkingLevel" => {
                if let Some(level) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    out[field] = json!(level.to_ascii_lowercase());
                }
            }
            "thinkingBudget" => {
                if let Some(n) = value.as_f64() {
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
