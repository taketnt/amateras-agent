//! Metadata only. Credential material remains in the host's local credential store.
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};
pub fn token_dir(home: &Path) -> PathBuf {
    home.join("mcp-tokens")
}
pub fn safe_filename(name: &str) -> String {
    let value: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let value: String = value.trim_matches('_').chars().take(128).collect();
    if value.is_empty() {
        "default".to_owned()
    } else {
        value
    }
}
pub fn remaining_seconds(expiry: &Value, now: f64) -> u64 {
    expiry
        .as_f64()
        .map(|t| t - now)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or_default() as u64
}
pub fn resource_key(url: &str) -> Result<String, &'static str> {
    let raw = super::super::errors::validate_remote_mcp_url("", url)?;
    let (scheme, rest) = raw.split_once("://").ok_or("invalid resource")?;
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let suffix = if scheme == "https" { ":443" } else { ":80" };
    let host = authority
        .strip_suffix(suffix)
        .unwrap_or(authority)
        .to_ascii_lowercase();
    let path = path.trim_end_matches('/');
    Ok(if path.is_empty() {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}/{path}")
    })
}
#[derive(Default)]
pub struct TokenBindings {
    bindings: HashMap<(String, String), String>,
}
impl TokenBindings {
    pub fn bind_issuer(
        &mut self,
        server: &str,
        resource: &str,
        issuer: &str,
    ) -> Result<(), &'static str> {
        if server.trim().is_empty() {
            return Err("missing server");
        }
        let key = (server.to_owned(), resource_key(resource)?);
        super::coordinator::validate_issuer(issuer)?;
        if self.bindings.get(&key).is_some_and(|v| v != issuer) {
            return Err("issuer mismatch");
        }
        self.bindings.insert(key, issuer.to_owned());
        Ok(())
    }
    pub fn configured_client_issuer(&self, server: &str, resource: &str) -> Option<&str> {
        self.bindings
            .get(&(server.to_owned(), resource_key(resource).ok()?))
            .map(String::as_str)
    }
    pub fn forget(&mut self, server: &str, resource: &str) -> Result<bool, &'static str> {
        Ok(self
            .bindings
            .remove(&(server.to_owned(), resource_key(resource)?))
            .is_some())
    }
}
/// Use a separate local metadata database to serialize refresh attempts.
pub fn with_refresh_fence<T>(
    db: &mut Connection,
    server: &str,
    timeout: Duration,
    refresh: impl FnOnce() -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    if server.trim().is_empty() || timeout.as_millis() > i32::MAX as u128 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let previous: u32 = db.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?;
    db.busy_timeout(timeout)?;
    let result = (|| {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS mcp_refresh_fences(server TEXT PRIMARY KEY, generation INTEGER NOT NULL)")?;
        tx.execute("INSERT INTO mcp_refresh_fences VALUES(?,1) ON CONFLICT(server) DO UPDATE SET generation=generation+1",params![server])?;
        let value = refresh()?;
        tx.commit()?;
        Ok(value)
    })();
    db.busy_timeout(Duration::from_millis(previous.into()))?;
    result
}

crate::native::failure::named! {
    RefreshFenceTimeout: ["RuntimeError", "Exception"],
}
