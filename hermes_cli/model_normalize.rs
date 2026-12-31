//! Model identifiers are normalized only for the explicitly selected route.
pub fn detect_vendor(model: &str) -> Option<String> {
    let name = model.trim().to_ascii_lowercase();
    if let Some((vendor, _)) = name.split_once('/') {
        return (!vendor.is_empty()).then(|| vendor.to_owned());
    }
    [
        ("claude", "anthropic"),
        ("gpt", "openai"),
        ("o1", "openai"),
        ("o3", "openai"),
        ("o4", "openai"),
        ("gemini", "google"),
        ("gemma", "google"),
        ("deepseek", "deepseek"),
        ("glm", "z-ai"),
        ("kimi", "moonshotai"),
        ("minimax", "minimax"),
        ("grok", "x-ai"),
        ("qwen", "qwen"),
        ("mimo", "xiaomi"),
        ("trinity", "arcee-ai"),
        ("nemotron", "nvidia"),
        ("llama", "meta-llama"),
        ("step", "stepfun"),
    ]
    .into_iter()
    .find_map(|(prefix, vendor)| name.starts_with(prefix).then(|| vendor.to_owned()))
}

fn canonical(provider: &str) -> String {
    let provider = provider.trim().to_ascii_lowercase();
    match provider.as_str() {
        "claude" | "claude-code" => "anthropic".into(),
        "chatgpt" | "chatgpt-codex" | "codex" => "openai-codex".into(),
        _ => provider,
    }
}

fn strip_matching<'a>(model: &'a str, provider: &str) -> &'a str {
    let Some((prefix, rest)) = model.split_once(['/', ':']) else {
        return model;
    };
    if !rest.trim().is_empty() && canonical(prefix) == provider {
        rest.trim()
    } else {
        model
    }
}

pub fn normalize_model_for_provider(input: &str, provider: &str) -> String {
    let name = input.trim();
    let provider = canonical(provider);
    match provider.as_str() {
        "openrouter" if !name.contains('/') => {
            detect_vendor(name).map_or_else(|| name.to_owned(), |vendor| format!("{vendor}/{name}"))
        }
        "anthropic" => {
            let bare = strip_matching(name, &provider);
            if bare.contains('/') {
                bare.to_owned()
            } else {
                bare.replace('.', "-")
            }
        }
        "openai-codex" => {
            let bare = strip_matching(name, &provider);
            if bare == name {
                name.strip_prefix("openai/")
                    .or_else(|| name.strip_prefix("openai:"))
                    .unwrap_or(name)
                    .to_owned()
            } else {
                bare.to_owned()
            }
        }
        "custom" => strip_matching(name, &provider).to_owned(),
        _ => name.to_owned(),
    }
}

pub fn matches_matching_prefix_strip_providers(value: &str) -> bool {
    matches!(
        value,
        "zai"
            | "kimi-coding"
            | "kimi-coding-cn"
            | "minimax"
            | "minimax-oauth"
            | "minimax-cn"
            | "alibaba"
            | "qwen-oauth"
            | "xiaomi"
            | "arcee"
            | "ollama-cloud"
            | "nebius-token-factory"
            | "custom"
            | "gemini"
            | "xai"
    )
}

pub fn lookup_deepseek_retired_aliases(key: &str) -> Option<&'static str> {
    match key {
        "deepseek-chat" | "deepseek-reasoner" => Some("deepseek-flash"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_specific_names() {
        for (input, route, expected) in [
            ("anthropic:claude-4.6", "anthropic", "claude-4-6"),
            ("other/claude-4.6", "anthropic", "other/claude-4.6"),
            ("openai/gpt-5.4", "openai-codex", "gpt-5.4"),
            ("myorg/test.v1", "custom", "myorg/test.v1"),
            ("claude-4.6", "openrouter", "anthropic/claude-4.6"),
            ("repo/gpt-5", "openrouter", "repo/gpt-5"),
            ("unknown", "openrouter", "unknown"),
        ] {
            assert_eq!(normalize_model_for_provider(input, route), expected);
        }
    }
}
