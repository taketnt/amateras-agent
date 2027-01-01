//! Recover native route sources without consuming queued admissions.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_envelope::restore_native_source,
};
use crate::persistence::authority::admissions::AdmissionRepository;
use serde_json::Value;
use std::time::Duration;

pub const RECOVERY_RETRY_DELAYS: [u64; 4] = [5, 30, 120, 300];
fn latest_native(repo: &impl AdmissionRepository, owner: &str) -> SessionResult<Option<Value>> {
    Ok(repo
        .latest_admission(owner, "native_text_v1", None)
        .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?
        .map(|row| Value::Object(row.payload)))
}
pub fn recovered_native_source(
    repo: &impl AdmissionRepository,
    entry: &Value,
    owner: &str,
    restore: impl FnOnce(&Value) -> SessionResult<Value>,
) -> SessionResult<Value> {
    if let Some(payload) = latest_native(repo, owner)? {
        let env = &payload["native_text_v1"];
        if env["route"].is_string()
            && env["route"] == entry["session_key"]
            && env["provenance"].get("relay").is_none()
        {
            if let Ok(source) = restore_native_source(&payload) {
                return Ok(source);
            }
        }
    }
    restore(entry)
}
pub fn verified_restored_relay_source<'a, R: AdmissionRepository + 'a>(
    authorities: impl IntoIterator<Item = (&'a R, &'a str)>,
    entry: &Value,
    mut verify: impl FnMut(&Value, &Value) -> bool,
) -> SessionResult<Option<Value>> {
    for (repo, owner) in authorities {
        let Some(payload) = latest_native(repo, owner)? else {
            continue;
        };
        let env = &payload["native_text_v1"];
        if env["route"].is_string()
            && env["route"] == entry["session_key"]
            && env["provenance"].get("relay").is_some()
        {
            if let Ok(source) = restore_native_source(&payload) {
                if verify(env, &source) {
                    return Ok(Some(source));
                }
            }
        }
    }
    Ok(None)
}
pub async fn recover_after_late_connection<
    F: std::future::Future<Output = SessionResult<()>>,
    S: std::future::Future<Output = ()>,
>(
    running: impl Fn() -> bool,
    mut recover: impl FnMut() -> F,
    mut delay: impl FnMut(Duration) -> S,
) -> SessionResult<()> {
    if !running() {
        return Ok(());
    }
    let mut result = recover().await;
    for seconds in RECOVERY_RETRY_DELAYS {
        if result.is_ok() || !running() {
            break;
        }
        delay(Duration::from_secs(seconds)).await;
        if !running() {
            return Ok(());
        }
        result = recover().await;
    }
    result
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        provenance => {},
        route,
    }
}

crate::native::inputs::required! {
    Payload {
        native_text_v1,
    }
}
