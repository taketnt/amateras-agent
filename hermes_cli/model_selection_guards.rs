//! Local selection warnings, with no probes, pricing, inference or credential access.
use super::model_data_policy_guard::data_training_warning;
use serde_json::Value;

pub const DEFAULT_CONTEXT_CACHE_SWITCH_THRESHOLD: u64 = 100_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionWarning {
    pub kind: &'static str,
    pub title: &'static str,
    pub model: String,
    pub provider: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionContext {
    pub context_tokens: u64,
    pub current_model: Option<String>,
}

fn integer(value: &Value) -> Option<u64> {
    match value {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().map(|v| v as u64)),
        Value::String(s) => s
            .trim()
            .parse::<i128>()
            .ok()
            .map(|v| v.clamp(0, u64::MAX as i128) as u64),
        Value::Bool(b) => Some(u64::from(*b)),
        _ => None,
    }
}

pub fn selection_context_for_agent(agent: &Value) -> Option<SelectionContext> {
    let measured = integer(&agent["context_compressor"]["last_prompt_tokens"])?;
    (measured > 0).then(|| SelectionContext {
        context_tokens: measured,
        current_model: agent["model"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    })
}

pub fn context_cache_threshold(config: &Value) -> u64 {
    integer(&config["model"]["switch_context_confirm_tokens"])
        .unwrap_or(DEFAULT_CONTEXT_CACHE_SWITCH_THRESHOLD)
}

fn grouped(n: u64) -> String {
    let mut text = n.to_string();
    let mut i = text.len();
    while i > 3 {
        i -= 3;
        text.insert(i, ',');
    }
    text
}

pub fn selection_warnings(
    model: &str,
    provider: Option<&str>,
    base_url: Option<&str>,
    config: &Value,
    include: Option<&[&str]>,
    context: Option<&SelectionContext>,
) -> Vec<SelectionWarning> {
    let wanted = |kind: &str| include.is_none_or(|kinds| kinds.contains(&kind));
    let mut warnings = Vec::new();
    if wanted("data_policy") {
        if let Some(warning) = data_training_warning(model, provider, base_url) {
            warnings.push(SelectionWarning {
                kind: "data_policy",
                title: "Data-Training Tier Warning",
                model: warning.model,
                provider: warning.provider,
                message: warning.message.to_owned(),
            });
        }
    }
    let Some(ctx) = context else {
        return warnings;
    };
    let model = model.trim();
    let threshold = context_cache_threshold(config);
    if wanted("context_cache")
        && !model.is_empty()
        && threshold != 0
        && ctx.context_tokens >= threshold
        && ctx.current_model.as_deref().map(str::trim) != Some(model)
    {
        warnings.push(SelectionWarning {
            kind: "context_cache",
            title: "Large Context Switch Warning",
            model: model.into(),
            provider: provider.unwrap_or_default().trim().into(),
            message: format!(
                "!!! LARGE CONTEXT MODEL SWITCH !!!\n\nThis session holds ~{} tokens of context.\n\
                 Switching to {model} makes the next reply re-read the context without the previous model's cache.\n\n\
                 model.switch_context_confirm_tokens is {} (0 disables this check).\n\
                 Confirm only if you intend to switch now.",
                grouped(ctx.context_tokens), grouped(threshold)
            ),
        });
    }
    warnings
}

pub fn combined_message(warnings: &[SelectionWarning]) -> String {
    warnings
        .iter()
        .map(|w| w.message.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn combined_selection_warning(warnings: &[SelectionWarning]) -> Option<SelectionWarning> {
    let first = warnings.first()?;
    if warnings.len() == 1 {
        return Some(first.clone());
    }
    Some(SelectionWarning {
        kind: "multiple",
        title: "Model Selection Warning",
        model: first.model.clone(),
        provider: first.provider.clone(),
        message: combined_message(warnings),
    })
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        switch_context_confirm_tokens,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ModelCfg {
        switch_context_confirm_tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn confirmation_uses_live_measurements_only() {
        assert!(selection_context_for_agent(&json!({"session_prompt_tokens":500000})).is_none());
        let context = selection_context_for_agent(&json!({
            "context_compressor":{"last_prompt_tokens":"100000"},"model":"old"
        }))
        .unwrap();
        let warn = |name: &str, config: &Value| {
            selection_warnings(name, Some("custom"), None, config, None, Some(&context))
        };
        assert!(warn(" old ", &Value::Null).is_empty());
        assert!(warn("new", &json!({"model":{"switch_context_confirm_tokens":0}})).is_empty());
        let warnings = warn("new-contributor", &Value::Null);
        assert_eq!(warnings[0].kind, "data_policy");
        let merged = combined_selection_warning(&warnings).unwrap();
        assert_eq!(merged.kind, "multiple");
        assert!(merged.message.contains("100,000"));
    }
}
