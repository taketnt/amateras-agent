//! Capability-checked card admission for a bound, local gateway.
use crate::gateway::plugin_cards::{CardPosts, CardSink};
use crate::gateway::plugin_messages::{resolve, BoundRoute};
use crate::persistence::authority::admissions::AdmissionRepository;
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

pub const CAPABILITY: &str = "conversation.cards";
pub const TIMEOUT: Duration = Duration::from_secs(30);

pub enum Target<'a> {
    Session(&'a str),
    Origin(&'a Value),
}

pub fn error(code: &str) -> Value {
    let mut result = json!({"ok":false,"error":code});
    if matches!(code, "cancelled" | "post_failed" | "timeout") {
        result["certain"] = json!(false);
    }
    result
}

pub fn target<'a>(
    session_key: Option<&'a str>,
    origin: Option<&'a Value>,
    bound: Option<&'a str>,
) -> Result<Target<'a>, &'static str> {
    let key = session_key.filter(|k| !k.is_empty());
    if let Some(where_) = origin {
        if key.is_some() || !where_.is_object() {
            return Err("invalid_target");
        }
        return Ok(Target::Origin(where_));
    }
    key.or(bound)
        .filter(|k| !k.is_empty())
        .map(Target::Session)
        .ok_or("no_conversation")
}

pub trait CardContext: CardSink {
    fn granted_in_own_home(&self, home: &Path, plugin: &str, capability: &str) -> bool;
}

pub struct Request<'a> {
    pub home: &'a Path,
    pub plugin: &'a str,
    pub owner: &'a str,
    pub nonce: &'a str,
    pub session_key: Option<&'a str>,
    pub origin: Option<&'a Value>,
    pub route: Option<&'a BoundRoute<'a>>,
    pub card: &'a Value,
}

/// The route is resolved by the trusted gateway, never synthesized from the supplied origin.
pub fn post(
    request: &Request<'_>,
    posts: &CardPosts,
    repo: &impl AdmissionRepository,
    context: &mut impl CardContext,
    generate_id: impl FnOnce() -> String,
) -> Value {
    if !super::plugin_catalog::adopted(request.plugin)
        || !context.granted_in_own_home(request.home, request.plugin, CAPABILITY)
    {
        return error("consent_required");
    }
    let selected = match target(
        request.session_key,
        request.origin,
        request.route.map(|r| r.session_key),
    ) {
        Ok(t) => t,
        Err(e) => return error(e),
    };
    let Some(route) = request.route else {
        return error("gateway_unavailable");
    };
    let key = match selected {
        Target::Session(key) => key,
        Target::Origin(origin) if origin == route.source => route.session_key,
        Target::Origin(_) => return error("no_conversation"),
    };
    let resolved = match resolve(
        key,
        Some(route),
        None,
        request.home,
        request.plugin,
        request.nonce,
        context,
    ) {
        Ok(v) => v,
        Err(e) => return error(e),
    };
    posts.post(
        &resolved,
        request.card,
        request.owner,
        repo,
        context,
        generate_id,
    )
}

pub const TIMEOUT_S: f64 = 30.0;
pub const POLL_S: f64 = 0.25;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_is_unambiguous() {
        assert!(target(Some("s"), Some(&json!({})), None).is_err());
        assert!(target(None, Some(&json!(false)), Some("s")).is_err());
        assert!(matches!(
            target(None, None, Some("s")),
            Ok(Target::Session("s"))
        ));
    }

    #[test]
    fn uncertain_outcomes_are_not_retried() {
        assert_eq!(error("timeout")["certain"], false);
        assert!(error("invalid_target").get("certain").is_none());
    }
}
