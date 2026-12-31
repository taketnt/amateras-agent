//! Offline RoomLink contracts. Verification of a signed grant is distinct
//! from admitting a run, which additionally requires the current reservation.
use super::platforms::api_server_room_grants::{digest, identifier, GrantCodec, IDENTITY};
pub use super::platforms::api_server_room_link::ROOM_LINK_ROUTES;
use crate::persistence::core::canonical::canonical_dumps;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::IpAddr;

pub const PROTOCOL_VERSION: u64 = 2;
pub const MAX_TOKEN_BYTES: usize = 16 * 1024;
pub const MAX_PROMPT_BYTES: usize = 256 * 1024;
pub const ROOM_GRANT_HEADER: &str = "X-Hermes-Room-Grant";
pub const ROOM_LINK_PREFIX: &str = "/api/room-link/";
pub const MAX_DISPATCH_GRANT_TTL_SECONDS: f64 = 86400.0;
pub const MAX_STATUS_GRANT_TTL_SECONDS: f64 = 2592000.0;
const SAVED: &str = "https://saved-machine.invalid/";
type Checked<T> = Result<T, &'static str>;
const BAD_URL: &str = "invalid RoomLink URL";

pub fn validate_room_link_url(value: &str) -> Checked<(String, &'static str)> {
    let raw = value.trim().trim_end_matches('/');
    if raw
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '?' | '#' | '\\'))
    {
        return Err(BAD_URL);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(BAD_URL)?;
    let authority = rest.split('/').next().ok_or(BAD_URL)?;
    let (host, suffix) = if let Some(ip) = authority.strip_prefix('[') {
        let (ip, suffix) = ip.split_once(']').ok_or(BAD_URL)?;
        ip.parse::<std::net::Ipv6Addr>().map_err(|_| BAD_URL)?;
        (ip, suffix)
    } else {
        let host = authority.split(':').next().ok_or(BAD_URL)?;
        if !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            || host
                .trim_end_matches('.')
                .split('.')
                .any(|l| l.is_empty() || l.len() > 63 || l.starts_with('-') || l.ends_with('-'))
        {
            return Err(BAD_URL);
        }
        (host, &authority[host.len()..])
    };
    if !suffix.is_empty() {
        let port = suffix.strip_prefix(':').ok_or(BAD_URL)?;
        if !port.bytes().all(|c| c.is_ascii_digit()) || port.parse::<u16>().is_err() {
            return Err(BAD_URL);
        }
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host == "saved-machine.invalid" {
        return Err(BAD_URL);
    }
    let security = if scheme.eq_ignore_ascii_case("https") {
        "tls"
    } else if scheme.eq_ignore_ascii_case("http")
        && (host == "localhost"
            || host.ends_with(".localhost")
            || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()))
    {
        "loopback"
    } else {
        return Err("https required outside loopback");
    };
    Ok((raw.to_owned(), security))
}
fn quote(s: &str) -> Checked<String> {
    if !identifier(&json!(s)) {
        return Err("invalid identifier");
    }
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    Ok(out)
}
fn unquote(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let a = (bytes.next()? as char).to_digit(16)?;
            let b = (bytes.next()? as char).to_digit(16)?;
            (a * 16 + b) as u8
        } else {
            b
        })
    }
    let value = String::from_utf8(out).ok()?;
    identifier(&json!(value)).then_some(value)
}
pub fn saved_machine_url(connection: &str, profile: &str) -> Checked<String> {
    Ok(format!(
        "{SAVED}{}/p/{}",
        quote(connection)?,
        quote(profile)?
    ))
}
pub fn saved_machine_target(url: &str) -> Option<(String, String)> {
    let (connection, profile) = url.strip_prefix(SAVED)?.split_once("/p/")?;
    Some((unquote(connection)?, unquote(profile)?))
}
pub fn stored_room_link_url(url: &str) -> Checked<(String, &'static str)> {
    if let Some((connection, profile)) = saved_machine_target(url) {
        return Ok((saved_machine_url(&connection, &profile)?, "tls"));
    }
    validate_room_link_url(url)
}
pub fn local_room_link_endpoint(url: &str) -> Value {
    if url.trim().is_empty() {
        return json!({"available":false,"reason":"not_configured"});
    }
    match validate_room_link_url(url) {
        Ok((url, security)) => json!({"available":true,"url":url,"transport_security":security}),
        Err(_) => json!({"available":false,"reason":"invalid_configuration"}),
    }
}
/// Configuration is supplied by the host for the served profile.
pub fn served_room_link_endpoint(
    profile: &str,
    own: &str,
    root: &str,
    override_url: Option<&str>,
) -> Value {
    let own = own.trim().trim_end_matches('/');
    let root = root.trim().trim_end_matches('/');
    if profile == "default" {
        return local_room_link_endpoint(override_url.unwrap_or(if own.is_empty() {
            root
        } else {
            own
        }));
    }
    if override_url.is_none() && !own.is_empty() && own != root {
        return local_room_link_endpoint(own);
    }
    let inherited = override_url.unwrap_or(root).trim().trim_end_matches('/');
    if inherited.is_empty() {
        return local_room_link_endpoint("");
    }
    match quote(profile) {
        Ok(p) => local_room_link_endpoint(&format!("{inherited}/p/{p}")),
        Err(_) => json!({"available":false,"reason":"invalid_configuration"}),
    }
}
fn canonical(v: &Value) -> String {
    let mut out = String::new();
    for code in canonical_dumps(v).encode_utf16() {
        if code <= 126 {
            out.push(code as u8 as char)
        } else {
            out.push_str(&format!("\\u{code:04x}"))
        }
    }
    out
}
fn hash_without(v: &Value, field: &str) -> String {
    let mut value = v.clone();
    if let Some(map) = value.as_object_mut() {
        map.remove(field);
    }
    format!("{:x}", Sha256::digest(canonical(&value)))
}
fn valid_policy(p: &Value) -> bool {
    let Some(sets) = p["enabled_toolsets"].as_array() else {
        return false;
    };
    p.as_object().is_some_and(|m| m.len() == 6)
        && p["version"] == 1
        && identifier(&p["target_profile"])
        && matches!(p["approval_mode"].as_str(), Some("manual" | "smart"))
        && p["max_iterations"]
            .as_u64()
            .is_some_and(|n| n > 0 && n < (1u64 << 53))
        && sets.len() <= 128
        && sets.iter().any(|v| v == "bot_room")
        && sets.iter().all(identifier)
        && sets.windows(2).all(|w| w[0].as_str() < w[1].as_str())
        && p["policy_digest"] == hash_without(p, "policy_digest")
}
fn endpoint_valid(endpoint: &Value) -> bool {
    match endpoint["available"].as_bool() {
        Some(false) => {
            endpoint.as_object().is_some_and(|m| m.len() == 2) && identifier(&endpoint["reason"])
        }
        Some(true) => {
            endpoint.as_object().is_some_and(|m| m.len() == 3)
                && endpoint["url"].as_str().is_some_and(|u| {
                    validate_room_link_url(u)
                        .is_ok_and(|(url, s)| url == u && endpoint["transport_security"] == s)
                })
        }
        None => false,
    }
}
#[derive(Clone, Debug)]
pub struct GatewayRoomCatalog(Value);
impl GatewayRoomCatalog {
    pub fn from_mapping(v: &Value) -> Checked<Self> {
        let bad = "invalid room catalog";
        let versions = v["protocol_versions"].as_array().ok_or(bad)?;
        let links = v["link_modes"].as_array().ok_or(bad)?;
        let endpoint = v.get("endpoint");
        if v.as_object().ok_or(bad)?.len() != 8 + usize::from(endpoint.is_some())
            || !identifier(&v["installation_id"])
            || versions.is_empty()
            || versions.iter().any(|n| n.as_u64().is_none_or(|x| x == 0))
            || versions.windows(2).any(|w| w[0].as_u64() >= w[1].as_u64())
            || links.is_empty()
            || links.iter().enumerate().any(|(i, l)| {
                links[..i].contains(l)
                    || !matches!(
                        l.as_str(),
                        Some("direct" | "overlay" | "relay" | "pull" | "desktop")
                    )
            })
            || ["persistent_process", "text", "attachments"]
                .iter()
                .any(|&k| !v[k].is_boolean())
            || !valid_policy(&v["execution_policy"])
            || endpoint.is_some_and(|e| !endpoint_valid(e))
            || v["catalog_digest"] != hash_without(v, "catalog_digest")
        {
            return Err(bad);
        }
        Ok(Self(v.clone()))
    }
    pub fn as_mapping(&self) -> &Value {
        &self.0
    }
    pub fn endpoint_mapping(&self) -> Value {
        self.0
            .get("endpoint")
            .cloned()
            .unwrap_or_else(|| local_room_link_endpoint(""))
    }
}
#[allow(clippy::too_many_arguments)] // Keep the upstream call signature.
pub fn catalog_mapping(
    installation: &str,
    profile: &str,
    policy: &Value,
    endpoint: &Value,
    persistent: bool,
    versions: &[u64],
    modes: &[&str],
    text: bool,
    attachments: bool,
) -> Checked<Value> {
    if policy["target_profile"] != profile {
        return Err("target profile mismatch");
    }
    let mut links = Vec::new();
    for &mode in modes {
        if matches!(mode, "direct" | "relay") && !links.contains(&mode) {
            links.push(mode)
        }
    }
    let mut v = json!({"installation_id":installation,"protocol_versions":versions.iter().copied().collect::<BTreeSet<_>>(),
        "link_modes":links,"persistent_process":persistent && std::env::var("AMATERAS_DESKTOP").as_deref()!=Ok("1"),
        "text":text,"attachments":attachments,"execution_policy":policy,"endpoint":endpoint});
    v["catalog_digest"] = json!(hash_without(&v, "catalog_digest"));
    Ok(GatewayRoomCatalog::from_mapping(&v)?.0)
}
#[derive(Clone, Debug)]
pub struct HostedMemberDispatch(Value);
impl HostedMemberDispatch {
    pub fn as_mapping(&self) -> &Value {
        &self.0
    }
    pub fn from_mapping(v: &Value) -> Checked<Self> {
        let bad = "invalid room member dispatch";
        let prompt = v["prompt"].as_str().ok_or(bad)?;
        if v.as_object().ok_or(bad)?.len() != 17
            || v["protocol_version"] != PROTOCOL_VERSION
            || !scope_valid(v)
            || ["task_id", "cancellation_scope_id", "trace_id"]
                .iter()
                .any(|&k| !identifier(&v[k]))
            || ["execution_generation", "source_event_seq"]
                .iter()
                .any(|&k| v[k].as_u64().is_none_or(|n| n == 0))
            || !digest(&v["capability_digest"])
            || prompt.trim().is_empty()
            || prompt.contains('\0')
            || prompt.len() > MAX_PROMPT_BYTES
            || v["prompt_digest"] != format!("{:x}", Sha256::digest(prompt))
        {
            return Err(bad);
        }
        Ok(Self(v.clone()))
    }
}
fn scope_valid(v: &Value) -> bool {
    IDENTITY.iter().all(|&k| {
        if k == "authority_epoch" {
            v[k].as_i64().is_some_and(|n| n > 0)
        } else {
            identifier(&v[k])
        }
    }) && identifier(&v["target_profile"])
        && identifier(&v["target_install_id"])
        && digest(&v["execution_policy_digest"])
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
fn encode(input: &[u8]) -> String {
    let mut out = String::new();
    let mut bits = 0;
    let mut buf = 0u32;
    for &b in input {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(ALPHABET[((buf >> bits) & 63) as usize] as char)
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buf << (6 - bits)) & 63) as usize] as char)
    }
    out
}
fn decode(input: &str) -> Option<Vec<u8>> {
    if input.is_empty() || input.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::new();
    let mut bits = 0;
    let mut buf = 0u32;
    for b in input.bytes() {
        buf = (buf << 6) | ALPHABET.iter().position(|&x| x == b)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8)
        }
    }
    (buf & ((1 << bits) - 1) == 0).then_some(out)
}
fn parts(token: &str) -> Option<(Vec<u8>, [u8; 32])> {
    if token.len() > MAX_TOKEN_BYTES {
        return None;
    }
    let (body, signature) = token.split_once('.')?;
    Some((decode(body)?, decode(signature)?.try_into().ok()?))
}
fn valid_claims(v: &Value) -> bool {
    let Some(issued) = v["issued_at"].as_f64() else {
        return false;
    };
    let Some(expires) = v["expires_at"].as_f64() else {
        return false;
    };
    let Some(hard) = v
        .get("status_expires_at")
        .unwrap_or(&v["expires_at"])
        .as_f64()
    else {
        return false;
    };
    v.as_object()
        .is_some_and(|m| m.len() == 13 + usize::from(m.contains_key("status_expires_at")))
        && scope_valid(v)
        && v["version"] == PROTOCOL_VERSION
        && identifier(&v["grant_id"])
        && issued < expires
        && expires <= hard
        && expires <= issued + MAX_DISPATCH_GRANT_TTL_SECONDS
        && hard <= issued + MAX_STATUS_GRANT_TTL_SECONDS
        && v["permissions"].as_array().is_some_and(|list| {
            !list.is_empty()
                && list
                    .iter()
                    .all(|p| matches!(p.as_str(), Some("dispatch" | "status" | "approve" | "stop")))
        })
}
/// The host owns the installation secret, HMAC-SHA256 implementation,
/// constant-time MAC verification and secure random ID generation.
pub trait RoomMac {
    fn sign_bytes(&self, canonical_payload: &[u8]) -> Option<[u8; 32]>;
    fn verify_bytes(&self, payload: &[u8], signature: &[u8; 32]) -> bool;
    fn fresh_grant_id(&self) -> Option<String>;
}
pub struct LocalGrantCodec<'a>(pub &'a dyn RoomMac);
impl GrantCodec for LocalGrantCodec<'_> {
    fn fresh_id(&self) -> Option<String> {
        self.0.fresh_grant_id()
    }
    fn sign(&self, claims: &Value) -> Option<String> {
        if !valid_claims(claims) {
            return None;
        }
        let body = canonical(claims);
        if body.len() > MAX_TOKEN_BYTES {
            return None;
        }
        let sig = self.0.sign_bytes(body.as_bytes())?;
        let token = format!("{}.{}", encode(body.as_bytes()), encode(&sig));
        (token.len() <= MAX_TOKEN_BYTES).then_some(token)
    }
    fn verify_signature(&self, token: &str) -> Option<Value> {
        let (body, sig) = parts(token)?;
        if !body.is_ascii() || !self.0.verify_bytes(&body, &sig) {
            return None;
        }
        let v: Value = serde_json::from_slice(&body).ok()?;
        // Requiring the canonical wire representation rejects duplicate keys.
        (valid_claims(&v) && canonical(&v).as_bytes() == body.as_slice()).then_some(v)
    }
}
pub fn issue_room_grant(codec: &dyn GrantCodec, claims: &Value) -> Checked<String> {
    if !valid_claims(claims) {
        return Err("invalid room grant fields");
    }
    codec
        .sign(claims)
        .filter(|t| {
            t.len() <= MAX_TOKEN_BYTES && codec.verify_signature(t).as_ref() == Some(claims)
        })
        .ok_or("invalid room grant signature")
}
pub fn decode_room_grant(
    codec: &dyn GrantCodec,
    token: &str,
    permission: &str,
    now: f64,
) -> Checked<Value> {
    if token.len() > MAX_TOKEN_BYTES || !now.is_finite() {
        return Err("invalid room grant");
    }
    let v = codec
        .verify_signature(token)
        .filter(valid_claims)
        .ok_or("invalid room grant")?;
    let expires = if permission == "dispatch" {
        &v["expires_at"]
    } else {
        v.get("status_expires_at").unwrap_or(&v["expires_at"])
    };
    if now < v["issued_at"].as_f64().ok_or("invalid issue time")? - 30.0
        || now >= expires.as_f64().ok_or("invalid expiry")?
    {
        return Err("room grant expired or not active");
    }
    if !v["permissions"]
        .as_array()
        .is_some_and(|p| p.iter().any(|item| item == permission))
    {
        return Err("room grant permission denied");
    }
    Ok(v)
}
pub fn verify_room_grant(
    codec: &dyn GrantCodec,
    token: &str,
    dispatch: &HostedMemberDispatch,
    permission: &str,
    now: f64,
) -> Checked<Value> {
    let claims = decode_room_grant(codec, token, permission, now)?;
    let d = dispatch.as_mapping();
    if claims["version"] != d["protocol_version"]
        || IDENTITY
            .into_iter()
            .chain([
                "target_install_id",
                "target_profile",
                "execution_policy_digest",
            ])
            .any(|k| claims[k] != d[k])
    {
        return Err("room grant scope mismatch");
    }
    Ok(claims)
}
// These unverified scheduling hints must never authorize a request.
fn hint(token: &str) -> Option<Value> {
    serde_json::from_slice(&parts(token)?.0).ok()
}
pub fn room_grant_hard_expiry(token: &str, now: f64) -> f64 {
    hint(token)
        .and_then(|v| {
            v.get("status_expires_at")
                .unwrap_or(&v["expires_at"])
                .as_f64()
        })
        .unwrap_or(now + MAX_STATUS_GRANT_TTL_SECONDS)
}
pub fn room_grant_matches_scope(token: &str, scope: &Value) -> bool {
    hint(token).is_some_and(|v| {
        IDENTITY
            .into_iter()
            .all(|k| !scope[k].is_null() && v[k] == scope[k])
    })
}
pub fn room_grant_needs_dispatch_refresh(token: &str, now: f64, leeway: f64) -> bool {
    !now.is_finite()
        || hint(token)
            .and_then(|v| v["expires_at"].as_f64())
            .is_none_or(|expiry| now + leeway.max(0.0) >= expiry)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("AMATERAS_ROOM_LINK_URL", InputType::Text, None),
    ]
};

crate::native::failure::named! {
    HostedRoomPeerError: ["ValueError", "Exception"],
    HostedRoomGrantError: ["HostedRoomPeerError", "ValueError", "Exception"],
}

pub const ORDERED_GRANT_SCOPE: &[&str] = &[
    "grant_id",
    "room_id",
    "home_install_id",
    "authority_gateway_id",
    "authority_epoch",
    "member_id",
    "target_install_id",
    "target_profile",
];
