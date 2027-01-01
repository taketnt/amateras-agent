//! Local-only claim request parsing. Authorization is verified before body access.
use super::apply::{apply_claim, Failure, LocalStore};
use crate::gateway::run_api::read_bounded_http_body;
use serde_json::{json, Value};
use std::{io::Read, net::IpAddr};
pub const MAX_BODY: usize = 1024 * 1024;
pub struct Request<'a> {
    pub method: &'a str,
    pub peer: IpAddr,
    pub serving: bool,
    pub available: bool,
    pub authorization_count: usize,
    pub length: Option<&'a str>,
}
/// The verifier consumes local authorization out of band. Never accept an auth store,
/// arbitrary environment, or prompt override in an incoming claim.
pub fn claim_pool_instance(
    req: &Request<'_>,
    body: impl Read,
    verify: impl FnOnce() -> bool,
    store: &mut impl LocalStore,
) -> (u16, Value) {
    if req.method != "POST" || !req.peer.is_loopback() || !req.serving || !req.available {
        return (404, json!({"detail":"Not Found"}));
    }
    if req.authorization_count != 1 || !verify() {
        return (401, json!({"detail":"Unauthorized"}));
    }
    let Ok(raw) = read_bounded_http_body(body, req.length, MAX_BODY) else {
        return (413, json!({"detail":"Invalid claim size."}));
    };
    let invalid = (422, json!({"detail":"Invalid claim."}));
    let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
        return invalid;
    };
    let Some(map) = value.as_object() else {
        return invalid;
    };
    if map
        .keys()
        .any(|k| !matches!(k.as_str(), "auth_json" | "env" | "config" | "soul"))
        || !value["auth_json"].is_null()
        || !value["soul"].is_null()
        || map
            .get("env")
            .is_some_and(|v| v.as_object().is_none_or(|m| !m.is_empty()))
    {
        return invalid;
    }
    let empty = json!({});
    let patch = map.get("config").unwrap_or(&empty);
    if !patch.is_object() {
        return invalid;
    }
    match apply_claim(store, patch) {
        Ok(()) => (200, json!({"ok":true})),
        Err(Failure::Invalid) => invalid,
        Err(Failure::Claimed) => (
            409,
            json!({"detail":"This instance has already been claimed."}),
        ),
        Err(Failure::Locked) => (409, json!({"detail":"Locked settings cannot be claimed."})),
        Err(Failure::Unavailable) => (
            502,
            json!({"detail":"The gateway did not apply the claim."}),
        ),
    }
}

crate::native::inputs::required! {
    Scope {
        method,
    }
}
