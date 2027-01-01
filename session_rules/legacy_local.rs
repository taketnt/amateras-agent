//! Offline adoption of pre-routing history. Only pass an OwnerRule on a
//! single-owner host; a shared service must not equate different sign-ins.
use serde_json::Value;
use std::collections::HashSet;

pub const AUTH_SUBJECT_PREFIX: &str = "auth:v1:";
const LOCAL: [&str; 7] = ["cli", "tui", "gui", "desktop", "oneshot", "tool", "acp"];
const NON_CLIENT: [&str; 15] = [
    "cron",
    "subagent",
    "kanban",
    "bot_room",
    "a2a",
    "webhook",
    "api_server",
    "import",
    "recovered",
    "curator",
    "batch",
    "homeassistant",
    "webui",
    "local",
    "unknown",
];

/// Host-supplied policy. Include all reserved messaging platforms, even if unavailable.
#[derive(Debug, Clone)]
pub struct OwnerRule {
    pub host_subject: String,
    pub login_providers: HashSet<String>,
    pub messaging_labels: HashSet<String>,
}

pub fn parse_authenticated_subject(subject: &str) -> Option<[String; 3]> {
    serde_json::from_str(subject.strip_prefix(AUTH_SUBJECT_PREFIX)?).ok()
}

pub fn login_label(subject: &str) -> Option<String> {
    let [provider, issuer, user] = parse_authenticated_subject(subject)?;
    let (provider, user) = (provider.trim(), user.trim());
    if !issuer.is_empty()
        || provider.is_empty()
        || user.is_empty()
        || provider.contains(':')
        || provider == "auth"
    {
        return None;
    }
    Some(format!("{provider}:{user}"))
}

fn owner_login(provider: &str, user: &str, rule: &OwnerRule) -> bool {
    !user.trim().is_empty()
        && if provider == "local" {
            user.trim() == rule.host_subject
        } else {
            rule.login_providers.contains(provider)
        }
}

pub fn same_owner(stored: &str, subject: &str, rule: Option<&OwnerRule>) -> bool {
    if stored == subject {
        return true;
    }
    if stored.is_empty() || subject.is_empty() {
        return false;
    }
    if login_label(subject).as_deref() == Some(stored) {
        return true;
    }
    let Some(rule) = rule.filter(|r| r.host_subject == subject) else {
        return false;
    };
    parse_authenticated_subject(stored)
        .is_some_and(|[provider, _, user]| owner_login(&provider, &user, rule))
        || stored
            .split_once(':')
            .is_some_and(|(provider, user)| provider != "nous" && owner_login(provider, user, rule))
}
pub fn owners_agree(first: &str, second: &str, rule: Option<&OwnerRule>) -> bool {
    same_owner(first, second, rule) || same_owner(second, first, rule)
}
fn binding_owner(saved: &str) -> Option<String> {
    let [_, owner] = serde_json::from_str::<[String; 2]>(saved).ok()?;
    Some(owner)
}
pub fn binding_names(saved: &str, subject: &str, rule: Option<&OwnerRule>) -> bool {
    binding_owner(saved).is_some_and(|owner| same_owner(&owner, subject, rule))
}
pub fn bindings_agree(first: Option<&str>, second: Option<&str>, rule: Option<&OwnerRule>) -> bool {
    if first == second {
        return true;
    }
    match (
        first.and_then(binding_owner),
        second.and_then(binding_owner),
    ) {
        (Some(a), Some(b)) => owners_agree(&a, &b, rule),
        _ => false,
    }
}

pub fn not_client_labels(rule: &OwnerRule) -> HashSet<&str> {
    LOCAL
        .into_iter()
        .chain(NON_CLIENT)
        .chain(rule.messaging_labels.iter().map(String::as_str))
        .collect()
}
pub fn client_label(source: &str, rule: Option<&OwnerRule>) -> bool {
    rule.is_some_and(|r| {
        !source.trim().is_empty()
            && !LOCAL.contains(&source)
            && !NON_CLIENT.contains(&source)
            && !r.messaging_labels.contains(source)
    })
}

fn present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::String(v) => !v.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn routed(row: &Value) -> bool {
    ["session_key", "chat_id", "origin_json"]
        .iter()
        .any(|k| present(&row[*k]))
}
pub fn client_history_row(row: &Value, rule: Option<&OwnerRule>) -> bool {
    row["source"]
        .as_str()
        .is_some_and(|s| client_label(s, rule))
        && !routed(row)
}
pub fn legacy_history_row(row: &Value, rule: Option<&OwnerRule>) -> bool {
    row["source"].as_str().is_some_and(|s| LOCAL.contains(&s)) || client_history_row(row, rule)
}
pub fn legacy_creation_source<'a>(row: &'a Value, rule: Option<&OwnerRule>) -> Option<&'a str> {
    if row["source"] == "desktop" || client_history_row(row, rule) {
        Some("gui")
    } else {
        row["source"].as_str()
    }
}
/// Historical account labels are matched locally. No provider is contacted.
pub fn legacy_account_label(row: &Value, rule: Option<&OwnerRule>) -> bool {
    (row["source"] == "desktop" || client_history_row(row, rule))
        && row["user_id"]
            .as_str()
            .is_some_and(|s| s.starts_with("nous:"))
}
pub fn login_owned_by(row: &Value, subject: &str, rule: Option<&OwnerRule>) -> bool {
    let Some(user) = row["user_id"].as_str() else {
        return false;
    };
    !subject.is_empty()
        && (same_owner(user, subject, rule)
            || rule.is_some_and(|r| {
                subject == r.host_subject
                    && row["source"] == "gui"
                    && r.login_providers.contains("nous")
                    && user
                        .strip_prefix("nous:")
                        .is_some_and(|id| !id.trim().is_empty())
            }))
}

pub fn validate_legacy_row(
    own_profile: &str,
    row: &Value,
    subject: Option<&str>,
    rule: Option<&OwnerRule>,
) -> Result<(), &'static str> {
    let own_profile = if own_profile.is_empty() {
        "default"
    } else {
        own_profile
    };
    let profile = &row["profile_name"];
    if !legacy_history_row(row, rule)
        || routed(row)
        || (present(&row["user_id"])
            && !legacy_account_label(row, rule)
            && !login_owned_by(row, subject.unwrap_or_default(), rule))
        || (!profile.is_null() && profile != "" && profile != own_profile)
    {
        return Err("not_found");
    }
    Ok(())
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        profile_name,
        source,
        user_id,
    }
}

crate::native::inputs::required! {
    Row {
        source,
    }
}

crate::native::inputs::checks! {
    Row {
        source_is_desktop ["source"] eq => "desktop",
        source_is_gui ["source"] eq => "gui",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn rule() -> OwnerRule {
        OwnerRule {
            host_subject: "uid:7".into(),
            login_providers: HashSet::from(["oidc".into(), "nous".into()]),
            messaging_labels: HashSet::from(["slack".into()]),
        }
    }
    #[test]
    fn labels_preserve_issuer_and_cannot_impersonate_a_subject() {
        assert_eq!(
            login_label(r#"auth:v1:[" oidc ",""," u:1 "]"#).as_deref(),
            Some("oidc:u:1")
        );
        for bad in [
            r#"auth:v1:["oidc","issuer","u"]"#,
            r#"auth:v1:["auth","","v1:[]"]"#,
            r#"auth:v1:["a:b","","u"]"#,
            r#"auth:v1:["a","",4]"#,
            "bad",
        ] {
            assert!(login_label(bad).is_none())
        }
    }
    #[test]
    fn host_adoption_is_deliberately_asymmetric() {
        let rule = rule();
        let r = Some(&rule);
        for stamp in [
            "oidc:someone",
            r#"auth:v1:["oidc","example","u"]"#,
            "local:uid:7",
        ] {
            assert!(same_owner(stamp, "uid:7", r));
            assert!(!same_owner("uid:7", stamp, r));
            assert!(owners_agree(stamp, "uid:7", r));
            assert!(!same_owner(stamp, "uid:7", None));
        }
        for stamp in ["slack:someone", "local:uid:8", "nous:someone", "oidc:  "] {
            assert!(!same_owner(stamp, "uid:7", r));
        }
    }
    #[test]
    fn moved_profile_does_not_orphan_valid_binding() {
        let old = r#"["old","oidc:user"]"#;
        assert!(binding_names(old, r#"auth:v1:["oidc","","user"]"#, None));
        assert!(bindings_agree(
            Some(old),
            Some(r#"["new","uid:7"]"#),
            Some(&rule())
        ));
        assert!(!binding_names(r#"[0,"uid:7"]"#, "uid:7", None));
        assert!(bindings_agree(None, None, None));
        assert!(!bindings_agree(None, Some(old), None));
    }
    #[test]
    fn routes_and_foreign_stamps_are_not_adoptable() {
        let rule = rule();
        let r = Some(&rule);
        let local = json!({"source":"cli","profile_name":"default"});
        assert!(validate_legacy_row("", &local, None, r).is_ok());
        for key in [
            "origin_json",
            "session_key",
            "chat_id",
            "profile_name",
            "user_id",
        ] {
            let mut row = local.clone();
            row[key] = "other".into();
            assert_eq!(
                validate_legacy_row("", &row, Some("uid:7"), r),
                Err("not_found")
            );
        }
        for source in ["api_server", "slack", "cron", "unknown", "a2a"] {
            assert!(validate_legacy_row("", &json!({"source":source}), None, r).is_err());
        }
    }
    #[test]
    fn client_labels_require_host_context() {
        let row = json!({"source":"ios","user_id":"nous:historic"});
        assert!(validate_legacy_row("", &row, None, None).is_err());
        assert!(validate_legacy_row("", &row, None, Some(&rule())).is_ok());
        assert_eq!(legacy_creation_source(&row, Some(&rule())), Some("gui"));
        let gui = json!({"source":"gui","user_id":"nous:historic"});
        assert!(!legacy_account_label(&gui, None));
        assert!(login_owned_by(&gui, "uid:7", Some(&rule())));
        assert!(!login_owned_by(&gui, "uid:8", Some(&rule())));
    }
}
