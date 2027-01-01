//! Owner equivalence is available only on explicitly single-owner installations.
use super::session_identity::{authenticated_subject, parse_authenticated_subject};
use crate::session_rules::legacy_local::{self, OwnerRule};
use serde_json::Value;
pub const BUNDLED_LOGINS: &[&str] = &["basic", "self-hosted", "session-token", "server-internal"];
fn login_provider(provider: &str, rule: &OwnerRule) -> bool {
    provider != "nous"
        && (BUNDLED_LOGINS.contains(&provider) || rule.login_providers.contains(provider))
}
pub fn principal_subject(identity: &Value, owner: Option<&OwnerRule>) -> String {
    let subject = authenticated_subject(identity);
    let Some(rule) = owner.filter(|r| !r.host_subject.is_empty()) else {
        return subject;
    };
    if identity["user_id"].as_str().is_none_or(str::is_empty) {
        return subject;
    }
    let provider = identity["provider"].as_str().unwrap_or_default().trim();
    let is_owner = if provider == "local" {
        parse_authenticated_subject(&subject)
            .is_some_and(|v| v[0] != "local" && login_provider(&v[0], rule))
    } else {
        login_provider(provider, rule)
    };
    if is_owner {
        rule.host_subject.clone()
    } else {
        subject
    }
}
pub fn same_owner(stored: &str, subject: &str, owner: Option<&OwnerRule>) -> bool {
    stored == subject || legacy_local::same_owner(stored, subject, owner)
}
pub fn owners_agree(first: &str, second: &str, owner: Option<&OwnerRule>) -> bool {
    same_owner(first, second, owner) || same_owner(second, first, owner)
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        provider || "",
        user_id,
    }
}

crate::native::inputs::checks! {
    Identity {
        has_user_id ["user_id"] truthy,
    }
}

crate::native::inputs::normalized! {
    Identity {
        provider_strip ["provider"] trim true true => "",
    }
}
