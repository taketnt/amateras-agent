//! Session identity from trusted host metadata. These helpers do not authenticate wire input.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::path::PathBuf;

pub const AUTH_SUBJECT_PREFIX: &str = "auth:v1:";

pub fn parse_authenticated_subject(subject: &str) -> Option<[String; 3]> {
    serde_json::from_str(subject.strip_prefix(AUTH_SUBJECT_PREFIX)?).ok()
}

fn text<'a>(data: &'a Value, key: &str) -> &'a str {
    data[key].as_str().unwrap_or_default()
}

pub fn is_authenticated_identity(identity: &Value) -> bool {
    let provider = text(identity, "provider");
    let user = text(identity, "user_id");
    !provider.trim().is_empty()
        && !user.trim().is_empty()
        && (provider, user) != ("server-internal", "server-internal")
}

/// Only private, host-minted receipts retain the legacy unqualified subject.
pub fn authenticated_subject(identity: &Value) -> String {
    let user = identity["user_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or("unbound");
    let provider = text(identity, "provider");
    if provider == "local"
        && !text(identity, "profile_id").is_empty()
        && !text(identity, "instance_id").is_empty()
        && identity.get("capabilities").is_some()
    {
        return user.to_owned();
    }
    let tuple = [provider, text(identity, "issuer"), user];
    let encoded = serde_json::to_string(&tuple).expect("string array");
    let mut result = String::from(AUTH_SUBJECT_PREFIX);
    // Python's compact ensure_ascii serialization escapes supplementary characters as UTF-16 pairs.
    for unit in encoded.encode_utf16() {
        if unit < 127 {
            result.push(unit as u8 as char)
        } else {
            write!(result, "\\u{unit:04x}").unwrap();
        }
    }
    result
}

pub fn authenticated_principal_digest(identity: &Value) -> String {
    let digest = format!(
        "{:x}",
        Sha256::digest(authenticated_subject(identity).as_bytes())
    );
    format!("principal:dashboard:{}", &digest[..32])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingIdentity {
    pub transport_profile: String,
    pub runtime_profile: String,
    pub authorization_home: PathBuf,
    pub runtime_home: PathBuf,
    pub multiplexed: bool,
}

fn name(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()).then_some(s)
}

/// A host-supplied profile lookup restricts both paths to profiles it serves.
/// No path is ever constructed from a profile name here.
pub fn resolve_identity(
    primary: &str,
    transport: Option<&str>,
    runtime: Option<&str>,
    multiplexed: bool,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<RoutingIdentity, &'static str> {
    let primary = name(primary).unwrap_or("default");
    let transport = if multiplexed {
        transport.and_then(name).unwrap_or(primary)
    } else {
        primary
    };
    let runtime = if multiplexed {
        runtime.and_then(name).unwrap_or(transport)
    } else {
        primary
    };
    let authorization_home = lookup(transport).ok_or("unknown transport profile")?;
    let runtime_home = if transport == runtime {
        authorization_home.clone()
    } else {
        lookup(runtime).ok_or("unknown runtime profile")?
    };
    Ok(RoutingIdentity {
        transport_profile: transport.into(),
        runtime_profile: runtime.into(),
        authorization_home,
        runtime_home,
        multiplexed,
    })
}

/// Legacy entries without a transport owner cannot establish an identity on restore.
pub fn restore_identity(
    primary: &str,
    transport: Option<&str>,
    runtime: Option<&str>,
    multiplexed: bool,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<Option<RoutingIdentity>, &'static str> {
    if !multiplexed || transport.and_then(name).is_none() {
        return Ok(None);
    }
    let runtime = runtime
        .and_then(name)
        .or_else(|| name(primary))
        .unwrap_or("default");
    resolve_identity(primary, transport, Some(runtime), true, lookup).map(Some)
}

crate::native::failure::named! {
    IdentityUnresolved: ["RuntimeError", "Exception"],
}

crate::native::inputs::selectors! {
    @module membership;
    Identity {
        capabilities ["capabilities"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        instance_id,
        issuer || "",
        profile_id,
    }
}

crate::native::inputs::checks! {
    Identity {
        has_instance_id ["instance_id"] truthy,
        provider_is_local ["provider"] eq => "local",
    }
}
