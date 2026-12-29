//! Credential presence diagnostics. Pool access stays within the local host.
use std::collections::BTreeSet;

pub fn pool_provider_for_env(name: &str) -> &'static str {
    match name {
        "OPENROUTER_API_KEY" => "openrouter",
        "ANTHROPIC_API_KEY" | "ANTHROPIC_TOKEN" | "CLAUDE_CODE_OAUTH_TOKEN" => "anthropic",
        "AZURE_FOUNDRY_API_KEY" => "azure-foundry",
        _ => "",
    }
}

/// Apply to a resolved local entry. A reference without a resolved value is absent.
/// Exhaustion and cooldown do not remove the credential.
pub fn entry_has_secret(access_token: Option<&str>, agent_key: Option<&str>) -> bool {
    [access_token, agent_key]
        .into_iter()
        .flatten()
        .map(str::trim)
        .any(|s| !s.is_empty() && !s.starts_with("env:"))
}

/// The reader returns only a presence bit and never initiates authentication.
pub fn pool_holds_credential_for<'a, E>(
    env_vars: impl IntoIterator<Item = &'a str>,
    mut local_presence: impl FnMut(&str) -> Result<bool, E>,
) -> bool {
    let mut seen = BTreeSet::new();
    for name in env_vars {
        let provider = pool_provider_for_env(name);
        if !provider.is_empty() && seen.insert(provider) {
            match local_presence(provider) {
                Ok(false) => continue,
                Ok(true) => return true,
                Err(_) => return false,
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_entries_and_duplicates_do_not_count() {
        assert!(!entry_has_secret(Some("  "), Some("env:UNSET")));
        assert!(entry_has_secret(None, Some("present")));
        let mut calls = Vec::new();
        let names = [
            "SLACK_TOKEN",
            "ANTHROPIC_TOKEN",
            "ANTHROPIC_API_KEY",
            "OPENROUTER_API_KEY",
        ];
        assert!(pool_holds_credential_for(names, |id| {
            calls.push(id.to_owned());
            Ok::<_, ()>(id == "openrouter")
        }));
        assert_eq!(calls, ["anthropic", "openrouter"]);
        assert!(!pool_holds_credential_for(names, |_| Err(())));
    }
}
