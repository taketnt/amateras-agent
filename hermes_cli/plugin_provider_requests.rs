//! Inspect provider requirements without handling tokens, signing, or sending requests.
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::Value;

pub fn declared_auth_providers(manifest: &Value) -> Vec<&str> {
    manifest["requires_auth"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|p| ADOPTED_PROVIDERS.contains(p))
        .collect()
}

pub fn requires_auth_notice(manifest: &Value) -> Option<String> {
    let auth = &manifest["requires_auth"];
    let oauth = &manifest["oauth"];
    if (auth.is_null() || auth.as_array().is_some_and(Vec::is_empty))
        && (oauth.is_null() || oauth.as_object().is_some_and(serde_json::Map::is_empty))
    {
        return None;
    }
    let selected = declared_auth_providers(manifest);
    let label = if selected.is_empty() {
        String::new()
    } else {
        format!(" ({})", selected.join(", "))
    };
    Some(format!("This plugin requests provider authentication{label}. Amateras does not forward credentials or sign plugin requests."))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    UnsupportedProvider,
    Undeclared,
    CredentialForwarding,
}

/// Pure preflight only. No URL, request body or authentication data is accepted.
pub fn provider_request_refusal(manifest: &Value, provider: &str) -> Refusal {
    if !ADOPTED_PROVIDERS.contains(&provider) {
        Refusal::UnsupportedProvider
    } else if !declared_auth_providers(manifest).contains(&provider) {
        Refusal::Undeclared
    } else {
        Refusal::CredentialForwarding
    }
}

crate::native::records::record! {
    pub struct ProviderResponse {
        status: i64,
        headers: std::collections::BTreeMap<String, String>,
        body: Vec<u8>,
    }
}

crate::native::failure::named! {
    ProviderNotSignedIn: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        portal_base_url || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Creds {
        base_url || "",
    }
}

crate::native::inputs::normalized! {
    State {
        portal_base_url_strip ["portal_base_url"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn never_grants_credentials_for_a_declaration() {
        let p = ADOPTED_PROVIDERS[0];
        let manifest = json!({"requires_auth":[p,"unknown"],"oauth":{"key":"do-not-display"}});
        assert_eq!(
            provider_request_refusal(&manifest, p),
            Refusal::CredentialForwarding
        );
        assert_eq!(
            provider_request_refusal(&manifest, "unknown"),
            Refusal::UnsupportedProvider
        );
        assert!(!requires_auth_notice(&manifest)
            .unwrap()
            .contains("do-not-display"));
        assert!(requires_auth_notice(&json!({})).is_none());
    }
}
