use super::entries::Entry;
use crate::agent::credential_source::Source;
pub fn normalize(provider: &str, entries: &mut [Entry]) {
    entries.sort_by_key(|e| e.priority);
    if provider != "anthropic" {
        return;
    }
    let rank = [
        "env:ANTHROPIC_TOKEN",
        "env:CLAUDE_CODE_OAUTH_TOKEN",
        "hermes_pkce",
        "claude_code",
        "env:ANTHROPIC_API_KEY",
    ];
    entries.sort_by(|a, b| {
        let order = |e: &Entry| {
            if Source::parse(&e.source) == Source::Manual {
                0
            } else {
                rank.iter()
                    .position(|&s| s == e.source)
                    .unwrap_or(rank.len())
                    + 1
            }
        };
        order(a).cmp(&order(b)).then_with(|| {
            if order(a) == 0 {
                a.priority.cmp(&b.priority)
            } else {
                a.label.cmp(&b.label)
            }
        })
    });
    for (i, e) in entries.iter_mut().enumerate() {
        e.priority = i as u64
    }
}

crate::hermes_cli::config::readers! {
    CpConfig {
        api_key,
        name,
        base_url,
    }
    Config {
        model,
    }
    ModelCfg {
        provider,
        base_url,
    }
}

pub fn matches_env_seed_profile_base_url(value: &str) -> bool {
    matches!(value, "kimi-coding" | "zai")
}
