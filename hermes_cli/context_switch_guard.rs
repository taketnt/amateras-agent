//! Preflight warnings from locally resolved model information and current occupancy.
use crate::persistence::conversation::messages::{ConversationRequest, MessageRepository};
use crate::persistence::core::identity::SessionId;
use serde_json::Value;

pub const MINIMUM_CONTEXT_LENGTH: u64 = 64_000;

/// The host supplies the same offline window resolver and compressor as the actual switch.
pub trait ContextPreview {
    fn resolve_window(&self, result: &Value, config: &Value) -> Option<u64>;
    fn estimate(&self, messages: &[Value]) -> Option<u64>;
    fn preview_threshold(&self, _model: &str, _length: u64, _provider: &str) -> Option<u64> {
        None
    }
}

fn grouped(value: u64) -> String {
    let raw = value.to_string();
    let mut out = String::new();
    for (index, digit) in raw.chars().enumerate() {
        if index > 0 && (raw.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn estimate_tokens(
    cc: &Value,
    messages: Option<&[Value]>,
    preview: &impl ContextPreview,
) -> Option<u64> {
    if let Some(rows) = messages {
        let protect = cc["protect_first_n"]
            .as_u64()
            .unwrap_or(3)
            .saturating_add(cc["protect_last_n"].as_u64().unwrap_or(20))
            .saturating_add(1);
        if rows.len() as u64 <= protect {
            return None;
        }
        if let Some(estimate) = preview.estimate(rows) {
            return Some(estimate);
        }
    }
    cc["last_prompt_tokens"].as_u64().filter(|v| *v > 0)
}

pub fn merge_preflight_compression_warning(
    result: &mut Value,
    agent: &Value,
    messages: Option<&[Value]>,
    config: &Value,
    preview: &impl ContextPreview,
) {
    let cc = &agent["context_compressor"];
    if result["success"] != true
        || agent["compression_enabled"] == false
        || !cc.is_object()
        || cc["_ineffective_compression_count"].as_u64().unwrap_or(0) >= 2
    {
        return;
    }
    let Some(new) = preview.resolve_window(result, config).filter(|v| *v > 0) else {
        return;
    };
    let Some(estimate) = estimate_tokens(cc, messages, preview) else {
        return;
    };
    let model = result["new_model"].as_str().unwrap_or_default();
    let provider = result["target_provider"].as_str().unwrap_or_default();
    let threshold = preview
        .preview_threshold(model, new, provider)
        .unwrap_or_else(|| {
            let ratio = cc["threshold_percent"].as_f64().unwrap_or(0.5);
            ((new as f64 * ratio) as u64).max(MINIMUM_CONTEXT_LENGTH)
        });
    if estimate < threshold {
        return;
    }
    let old = cc["context_length"].as_u64().unwrap_or(0);
    let mut warning = result["warning_message"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if !warning.is_empty() {
        warning.push_str(" | ");
    }
    if new < old {
        warning.push_str(&format!(
            "Context window shrinks ({} → {}). ",
            grouped(old),
            grouped(new)
        ));
    }
    warning.push_str(&format!(
        "Session is ~{} tokens; {model} allows {} (auto-compress at ~{}). Your next message will run preflight compression before the model replies.",
        grouped(estimate), grouped(new), grouped(threshold)
    ));
    result["warning_message"] = Value::String(warning);
}

pub fn enrich_model_switch_warnings_for_gateway(
    result: &mut Value,
    cached_agent: Option<&Value>,
    session_id: SessionId,
    repository: &impl MessageRepository,
    config: &Value,
    preview: &impl ContextPreview,
) {
    let Some(agent) = cached_agent else { return };
    let messages = repository
        .read_conversation(session_id, ConversationRequest::default())
        .ok()
        .map(|rows| {
            rows.iter()
                .map(|row| row.as_openai_message())
                .collect::<Vec<_>>()
        });
    merge_preflight_compression_warning(result, agent, messages.as_deref(), config, preview);
}

crate::hermes_cli::config::readers! {
    Cfg {
        model => {},
    }
    ModelCfg {
        context_length,
        default,
        model,
        provider,
        base_url,
    }
}

crate::native::inputs::required! {
    ModelCfg {
        context_length,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model => {},
    }
    ModelCfg {
        base_url,
        context_length,
        default_field ["default"],
        model,
        provider,
    }
}

crate::native::inputs::checks! {
    ModelCfg {
        context_length_is_not_null ["context_length"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Local;
    impl ContextPreview for Local {
        fn resolve_window(&self, _: &Value, _: &Value) -> Option<u64> {
            Some(100_000)
        }
        fn estimate(&self, _: &[Value]) -> Option<u64> {
            Some(64_000)
        }
    }

    #[test]
    fn protection_threshold_and_existing_warning() {
        let cc = json!({"context_length":200000,"last_prompt_tokens":90000});
        let agent = json!({"context_compressor":cc});
        let mut result = json!({"success":true,"new_model":"m","warning_message":"old"});
        let rows = vec![Value::Null; 25];
        merge_preflight_compression_warning(
            &mut result,
            &agent,
            Some(&rows[..24]),
            &Value::Null,
            &Local,
        );
        assert_eq!(result["warning_message"], "old");
        merge_preflight_compression_warning(&mut result, &agent, Some(&rows), &Value::Null, &Local);
        let text = result["warning_message"].as_str().unwrap();
        assert!(text.starts_with("old | Context window shrinks (200,000 → 100,000)."));
        assert!(text.contains("~64,000 tokens"));
    }

    #[test]
    fn lifetime_total_never_implies_pressure() {
        let agent = json!({"session_prompt_tokens":900000,"context_compressor":{}});
        let mut result = json!({"success":true});
        merge_preflight_compression_warning(&mut result, &agent, None, &Value::Null, &Local);
        assert!(result["warning_message"].is_null());
    }
}
