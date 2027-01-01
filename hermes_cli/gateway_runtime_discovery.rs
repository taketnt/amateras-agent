//! Strict framing and identity checks for the private local Gateway control channel.
use crate::gateway::control_socket::{CONTROL_PROTOCOL_VERSION, MAX_RESPONSE_BYTES};
use serde_json::Value;
use std::path::Path;

pub const IDENTIFY: &[u8] = b"{\"protocol\":1,\"verb\":\"identify\",\"id\":1}\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryError {
    Missing,
    Timeout,
    Refused(&'static str),
}

pub fn home_mode_unsafe(
    mode: u32,
    access_acl: Option<bool>,
    sole_primary_member: Option<bool>,
) -> bool {
    mode & 0o002 != 0
        || (mode & 0o020 != 0 && (access_acl != Some(false) || sole_primary_member != Some(true)))
}

#[cfg(unix)]
pub fn resolve_private_socket_path(
    home: &Path,
    uid: u32,
) -> Result<std::path::PathBuf, DiscoveryError> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let meta = home
        .symlink_metadata()
        .map_err(|_| DiscoveryError::Refused("unsafe_control_path"))?;
    if !meta.is_dir()
        || meta.uid() != uid
        || home_mode_unsafe(meta.mode(), None, None)
        || home.canonicalize().ok().as_deref() != Some(home)
    {
        return Err(DiscoveryError::Refused("unsafe_control_permissions"));
    }
    let direct = home.join("gateway.sock");
    let missing = match direct.symlink_metadata() {
        Ok(m) if m.file_type().is_socket() && m.uid() == uid => {
            if m.mode() & 0o077 == 0 {
                return Ok(direct);
            }
            false
        }
        Err(e) if e.kind() == ErrorKind::NotFound => true,
        _ => return Err(DiscoveryError::Refused("unsafe_control_path")),
    };
    if missing
        && home
            .join("gateway.sock.path")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
    {
        return Err(DiscoveryError::Missing);
    }
    crate::gateway::control_socket::resolve_client_socket_path(home, uid)
        .ok_or(DiscoveryError::Refused("unsafe_control_pointer"))
}

pub fn identify_response(data: &[u8]) -> Result<Value, DiscoveryError> {
    if data.len() > MAX_RESPONSE_BYTES {
        return Err(DiscoveryError::Refused("oversized_control_response"));
    }
    let end = data
        .iter()
        .position(|b| *b == b'\n')
        .ok_or(DiscoveryError::Refused("incomplete_control_response"))?;
    let invalid = DiscoveryError::Refused("invalid_control_response");
    let mut doc: Value = serde_json::from_slice(&data[..end]).map_err(|_| invalid)?;
    if doc["ok"] != true
        || doc["protocol"].as_u64() != Some(CONTROL_PROTOCOL_VERSION)
        || doc["id"].as_u64() != Some(1)
        || !doc["result"].is_object()
    {
        return Err(invalid);
    }
    Ok(doc["result"].take())
}

pub trait DiscoveryHost {
    /// Confirm home ownership and the exact local peer UID/session before
    /// writing. A refused or unverifiable peer is never a missing owner.
    fn identify_private(
        &self,
        home: &Path,
        request: &[u8],
        timeout: f64,
    ) -> Result<Vec<u8>, DiscoveryError>;
    /// None indicates that lock ownership could not be established.
    fn runtime_lock_active(&self, home: &Path) -> Option<bool>;
}

pub fn query_identify(
    host: &impl DiscoveryHost,
    home: &Path,
    timeout: f64,
) -> Result<Value, DiscoveryError> {
    if !timeout.is_finite() || timeout <= 0.0 {
        return Err(DiscoveryError::Timeout);
    }
    if !home.is_absolute() {
        return Err(DiscoveryError::Refused("unsafe_control_path"));
    }
    identify_response(&host.identify_private(home, IDENTIFY, timeout)?)
}

pub fn missing_owner_state(host: &impl DiscoveryHost, home: &Path) -> &'static str {
    match host.runtime_lock_active(home) {
        Some(true) => "starting",
        Some(false) => "absent",
        None => "inaccessible",
    }
}

crate::native::inputs::fields! {
    Response {
        id,
        ok,
        protocol,
        result,
    }
}

crate::native::inputs::required! {
    Response {
        result,
    }
}

crate::native::inputs::checks! {
    Response {
        ok_is_not_true ["ok"] ne => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_requires_exact_envelope() {
        let good = b"{\"id\":1,\"protocol\":1,\"ok\":true,\"result\":{}}\n";
        assert!(identify_response(good).is_ok());
        assert!(identify_response(&good[..good.len() - 1]).is_err());
        assert!(
            identify_response(b"{\"id\":2,\"protocol\":1,\"ok\":true,\"result\":{}}\n").is_err()
        );
        assert!(identify_response(&vec![0; MAX_RESPONSE_BYTES + 1]).is_err());
    }

    #[test]
    fn writable_group_requires_private_proof() {
        assert!(home_mode_unsafe(0o770, None, Some(true)));
        assert!(!home_mode_unsafe(0o770, Some(false), Some(true)));
        assert!(home_mode_unsafe(0o702, Some(false), Some(true)));
    }
}
