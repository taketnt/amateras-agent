//! Static provider-scoped picker and startup guidance. Never switch models.
use serde_json::Value;
use std::io::Write;

pub const CODEX_MODELS_DOC_URL: &str = "https://learn.chatgpt.com/docs/models#gpt-55-retirement";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModelRetirement {
    pub provider: &'static str,
    pub model: &'static str,
    pub retired_on: (u16, u8, u8),
    pub replacement: &'static str,
    pub scope: &'static str,
    pub source_url: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RetiredModelIssue {
    pub config_path: &'static str,
    pub configured_model: String,
    pub retirement: ModelRetirement,
}

fn codex(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "openai-codex" | "chatgpt" | "chatgpt-codex"
    )
}

pub fn model_retirement(provider: &str, model: &str) -> Option<ModelRetirement> {
    if !codex(provider) {
        return None;
    }
    let name = model.trim();
    let wire = match name.split_once(['/', ':']) {
        Some((prefix, rest)) if codex(prefix) || prefix == "openai" => rest,
        _ => name,
    };
    let id = wire.trim().to_ascii_lowercase();
    let (model, retired_on, replacement) = match id.strip_suffix("-900k").unwrap_or(&id) {
        "gpt-5.5" => ("gpt-5.5", (2026, 10, 14), "gpt-6.1-sol or gpt-6-luna"),
        "gpt-5.3-codex-spark" => ("gpt-5.3-codex-spark", (2026, 9, 14), ""),
        "gpt-5.4" => ("gpt-5.4", (2026, 8, 31), "gpt-6-sol"),
        "gpt-5.4-mini" => ("gpt-5.4-mini", (2026, 8, 31), "gpt-6-luna"),
        _ => return None,
    };
    Some(ModelRetirement {
        provider: "openai-codex",
        model,
        retired_on,
        replacement,
        scope: "Codex with ChatGPT sign-in; OpenAI API keys are not affected",
        source_url: CODEX_MODELS_DOC_URL,
    })
}

pub fn find_retired_primary_model(config: &Value) -> Option<RetiredModelIssue> {
    let cfg = &config["model"];
    let (config_path, name) = match cfg["default"].as_str() {
        Some(s) if !s.is_empty() => ("model.default", s),
        _ => ("model.model", cfg["model"].as_str()?),
    };
    Some(RetiredModelIssue {
        config_path,
        configured_model: name.trim().to_owned(),
        retirement: model_retirement(cfg["provider"].as_str()?, name)?,
    })
}

pub fn format_retirement_notice(issue: &RetiredModelIssue) -> String {
    let r = issue.retirement;
    let (year, month, day) = r.retired_on;
    let month = match month {
        8 => "August",
        9 => "September",
        10 => "October",
        _ => "",
    };
    let suggestion = if r.replacement.is_empty() {
        String::new()
    } else {
        format!(" (suggested: {})", r.replacement)
    };
    format!(
        "Your configured model {}/{} was retired on {month} {day}, {year} ({}) so every request fails with HTTP 400. Run `amateras model` to pick another model{suggestion}. Details: {}",
        r.provider, issue.configured_model, r.scope, r.source_url
    )
}

pub fn warn_retired_models_at_startup(config: &Value, mut stderr: impl Write) {
    if let Some(issue) = find_retired_primary_model(config) {
        let _ = writeln!(
            stderr,
            "\x1b[33m⚠ {}\x1b[0m\n",
            format_retirement_notice(&issue)
        );
    }
}

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
    ModelCfg {
        default,
        provider,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model,
    }
    ModelCfg {
        default_field ["default"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_codex_only() {
        assert!(model_retirement("openrouter", "openai/gpt-5.4").is_none());
        assert!(model_retirement("openai-codex", "other/gpt-5.4").is_none());
        for name in [
            "openai:GPT-5.4-900k",
            "openai/gpt-5.4",
            "openai-codex:gpt-5.4",
        ] {
            let r = model_retirement("chatgpt", name).unwrap();
            assert_eq!(r.replacement, "gpt-6-sol");
        }
    }

    #[test]
    fn primary_wins_and_startup_does_not_mutate() {
        let mut cfg = json!({"model":{"provider":"openai-codex","default":"other","model":"gpt-5.3-codex-spark"}});
        assert!(find_retired_primary_model(&cfg).is_none());
        cfg["model"]["default"] = json!("");
        let mut output = Vec::new();
        warn_retired_models_at_startup(&cfg, &mut output);
        let notice = String::from_utf8(output).unwrap();
        assert!(notice.contains("September 14, 2026"));
        assert!(!notice.contains("suggested"));
        assert_eq!(cfg["model"]["default"], "");
    }
}
