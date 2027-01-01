//! Discover a single cooperative local session. Never transfer its lease.
use crate::amateras_constants::get_amateras_home;
use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write, net::SocketAddr, path::Path, time::Duration};

const MAX_BYTES: usize = 65_536;
const INVALID: &str = "Shared runtime requires an explicit loopback address and port.";
const MISMATCH: &str = "Shared runtime handshake does not match the session owner.";
const FAILED: &str =
    "Local runtime attachment failed. Continue in the window that owns this session.";

fn local_origin<'a>(url: &'a str, scheme: &str) -> Result<(SocketAddr, &'a str), &'static str> {
    if url.contains(['#', '\\']) || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(INVALID);
    }
    let (protocol, rest) = url.split_once("://").ok_or(INVALID)?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let origin = rest[..end].parse::<SocketAddr>().map_err(|_| INVALID)?;
    if !scheme.eq_ignore_ascii_case(protocol)
        || !origin.ip().is_loopback()
        || origin.port() == 0
        || rest[..end].contains('%')
    {
        return Err(INVALID);
    }
    Ok((origin, &rest[end..]))
}

fn quote(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'-' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// An opaque registry entry. The host holds the key and uses HMAC-SHA256 in
/// lowercase hexadecimal. Verify in constant time against this same lease.
pub trait Owner {
    fn endpoint(&self) -> Option<&str>;
    fn sign(&self, message: &[u8]) -> Option<String>;
    fn verify(&self, message: &[u8], proof: &str) -> bool;
}

pub trait AttachHost {
    type Entry: Owner;
    /// Read only matching entries from this home's private registry, strictly.
    fn owners(&self, home: &Path, id: &str) -> Result<Vec<Self::Entry>, String>;
    /// Return 24 random bytes encoded as unpadded URL-safe base64.
    fn nonce(&self) -> Option<String>;
    /// Require explicit user authorization. No redirects, proxies or automatic
    /// credentials. Return only a successful, size-limited response body.
    fn local_get(
        &self,
        origin: SocketAddr,
        path: &str,
        timeout: Duration,
        limit: usize,
    ) -> Result<Vec<u8>, String>;
}

fn handshake(
    host: &impl AttachHost,
    owner: &impl Owner,
    home: &str,
    session_id: &str,
) -> Result<String, &'static str> {
    let endpoint = owner
        .endpoint()
        .ok_or("Session is already open and does not support attachment.")?;
    let (origin, suffix) = local_origin(endpoint, "http")?;
    if !matches!(suffix, "" | "/") {
        return Err(INVALID);
    }
    let nonce = host
        .nonce()
        .filter(|n| {
            n.len() == 32
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .ok_or(FAILED)?;
    let request = format!("hermes-session-attach-request:{session_id}:{nonce}");
    let proof = owner
        .sign(request.as_bytes())
        .filter(|v| {
            v.len() == 64
                && v.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or(FAILED)?;
    let path = format!(
        "/api/session-attach?session_id={}&nonce={nonce}&profile_home={}&client_proof={proof}",
        quote(session_id),
        quote(home)
    );
    let body = host
        .local_get(origin, &path, Duration::from_secs(3), MAX_BYTES)
        .map_err(|_| FAILED)?;
    if body.len() > MAX_BYTES {
        return Err("Shared runtime handshake response is too large.");
    }
    let reply: Value = serde_json::from_slice(&body).map_err(|_| FAILED)?;
    let url = reply["websocket_url"].as_str().ok_or(MISMATCH)?;
    let proof = reply["attach_proof"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(MISMATCH)?;
    let response = format!("hermes-session-attach:{session_id}:{nonce}:{home}:{url}");
    if reply["session_id"] != session_id
        || reply["nonce"] != nonce
        || reply["profile_home"] != home
        || !owner.verify(response.as_bytes(), proof)
    {
        return Err(MISMATCH);
    }
    let (socket, route) = local_origin(url, "ws")?;
    if socket != origin || route.split('?').next() != Some("/api/ws") {
        return Err("Shared runtime handshake returned a different endpoint.");
    }
    Ok(url.to_owned())
}

pub fn discover_attach_url(
    host: &impl AttachHost,
    session_id: &str,
    registry_home: Option<&Path>,
) -> Result<Option<String>, &'static str> {
    let home = match registry_home {
        Some(home) => home.to_owned(),
        None => get_amateras_home().map_err(|_| FAILED)?,
    }
    .canonicalize()
    .map_err(|_| FAILED)?;
    let owners = host.owners(&home, session_id).map_err(|_| FAILED)?;
    match owners.as_slice() {
        [] => Ok(None),
        [owner] => handshake(host, owner, home.to_str().ok_or(FAILED)?, session_id).map(Some),
        _ => Err("Session owner identity is ambiguous."),
    }
}

/// Only populate a private, local TUI launch environment. Never log its values.
pub fn configure_tui_attachment(
    host: &impl AttachHost,
    env: &mut BTreeMap<String, String>,
    session_id: Option<&str>,
    registry_home: Option<&Path>,
) -> Result<(), &'static str> {
    const KEY: &str = "AMATERAS_TUI_GATEWAY_URL";
    let Some(id) = session_id.filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    if env.get(KEY).is_none_or(|s| s.trim().is_empty()) {
        if let Some(url) = discover_attach_url(host, id, registry_home)? {
            env.insert(KEY.into(), url);
        }
    }
    Ok(())
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        session_id,
    }
    Reply {
        attach_proof || "",
        websocket_url,
    }
}

crate::native::inputs::required! {
    Owner {
        lease_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Owner {
        metadata || {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Local(bool, &'static str);
    impl Owner for Local {
        fn endpoint(&self) -> Option<&str> {
            Some("http://127.0.0.1:1900/")
        }
        fn sign(&self, _: &[u8]) -> Option<String> {
            Some("a".repeat(64))
        }
        fn verify(&self, message: &[u8], _: &str) -> bool {
            self.0 && message.ends_with(self.1.as_bytes())
        }
    }
    impl AttachHost for Local {
        type Entry = Local;
        fn owners(&self, _: &Path, _: &str) -> Result<Vec<Self>, String> {
            panic!()
        }
        fn nonce(&self) -> Option<String> {
            Some("b".repeat(32))
        }
        fn local_get(
            &self,
            _: SocketAddr,
            path: &str,
            timeout: Duration,
            limit: usize,
        ) -> Result<Vec<u8>, String> {
            assert!(path.contains("profile_home=%2Fmy+home"));
            assert!(!path.contains("lease_id"));
            assert_eq!((timeout.as_secs(), limit), (3, 65536));
            Ok(
                json!({"session_id":"one","nonce":self.nonce(),"profile_home":"/my home",
                "websocket_url":self.1,"attach_proof":"test"})
                .to_string()
                .into_bytes(),
            )
        }
    }

    #[test]
    fn reply_requires_proof_and_the_same_loopback_origin() {
        for endpoint in [
            "http://localhost:1",
            "http://127.0.0.1:0",
            "http://a@127.0.0.1:1",
            "http://192.0.2.1:1",
            "http://[::1]:2/#x",
        ] {
            assert!(local_origin(endpoint, "http").is_err());
        }
        assert!(local_origin("http://[::1]:2", "http").is_ok());
        let good = "ws://127.0.0.1:1900/api/ws?x=1";
        let call = |owner: Local| handshake(&owner, &owner, "/my home", "one");
        assert_eq!(call(Local(true, good)).unwrap(), good);
        assert!(call(Local(false, good)).is_err());
        assert!(call(Local(true, "ws://127.0.0.1:1901/api/ws")).is_err());
    }
}
