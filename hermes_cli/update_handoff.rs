//! Resume an explicitly approved local update in a new native process.
use crate::utils::files::{atomic_json_write_with, WriteOptions};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

pub const POST_SWAP_ENV: &str = "AMATERAS_UPDATE_POST_SWAP";
pub const HANDOFF_PID_ENV: &str = "AMATERAS_UPDATE_HANDOFF_PID";

pub fn is_post_swap_child(env: &BTreeMap<String, String>) -> bool {
    env.get(POST_SWAP_ENV).is_some_and(|s| s == "1")
}

pub fn write_handoff(root: &Path, payload: &Value) -> io::Result<PathBuf> {
    if !payload.is_object() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = root
        .join("logs/update_receipts")
        .join(format!("post_swap_{}.json", std::process::id()));
    let opts = WriteOptions {
        mode: Some(0o600),
        fsync_dir: true,
        ..Default::default()
    };
    atomic_json_write_with(&path, payload, &opts, false, true)?;
    Ok(path)
}

pub fn read_handoff(path: &Path) -> io::Result<Value> {
    let raw = fs::read_to_string(path)?;
    let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))?;
    if !value.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value)
}

pub fn post_swap_command(binary: &Path, handoff: &Path, tail: &[OsString]) -> Vec<OsString> {
    let mut args = vec![binary.as_os_str().to_owned(), "update".into()];
    args.extend_from_slice(tail);
    args.push("--post-swap".into());
    args.push(handoff.as_os_str().to_owned());
    args
}

/// The launcher supplies a filtered environment for this installation.
pub fn post_swap_child_env(mut allowed: BTreeMap<String, String>) -> BTreeMap<String, String> {
    allowed.insert(POST_SWAP_ENV.into(), "1".into());
    allowed.insert("AMATERAS_UPDATE_REEXEC".into(), "1".into());
    allowed
        .entry(HANDOFF_PID_ENV.into())
        .or_insert_with(|| std::process::id().to_string());
    allowed
}

pub fn takeover_request(payload: &Value, args: &[OsString]) -> io::Result<Value> {
    let mut map = payload
        .as_object()
        .cloned()
        .ok_or(io::ErrorKind::InvalidData)?;
    map.entry("desktop").or_insert_with(|| {
        json!(payload["had_desktop_app_before_update"]
            .as_bool()
            .unwrap_or(false))
    });
    map.entry("windows_resume")
        .or_insert_with(|| payload["windows_gateway_resume"].clone());
    map.entry("assume_yes")
        .or_insert_with(|| json!(args.iter().any(|s| s == "--yes")));
    map.entry("restart_update").or_insert(Value::Bool(false));
    Ok(Value::Object(map))
}

pub fn continue_legacy_post_swap(
    path: &Path,
    args: &[OsString],
    run: impl FnOnce(Value) -> io::Result<i32>,
) -> io::Result<i32> {
    let request = takeover_request(&read_handoff(path)?, args)?;
    let _ = fs::remove_file(path);
    run(request)
}

pub struct Retry {
    pub command: Vec<OsString>,
    pub reason: io::ErrorKind,
}

pub fn continue_update_in_fresh_interpreter(
    root: &Path,
    binary: &Path,
    payload: &Value,
    args: &[OsString],
    run: impl FnOnce(Value) -> io::Result<i32>,
) -> io::Result<Result<i32, Retry>> {
    let path = write_handoff(root, payload)?;
    let request = takeover_request(payload, args)?;
    Ok(run(request).map_err(|e| Retry {
        command: post_swap_command(binary, &path, args),
        reason: e.kind(),
    }))
}

crate::native::inputs::fields! {
    Payload {
        had_desktop_app_before_update => false,
        windows_gateway_resume,
    }
}

crate::native::inputs::edits! {
    Request {
        setdefault_restart_update insert ["restart_update"] => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_refusal_and_lock_owner_survive_handoff() {
        let request = takeover_request(&json!({"assume_yes":false}), &["--yes".into()]).unwrap();
        assert_eq!(request["assume_yes"], false);
        assert_eq!(request["restart_update"], false);
        let child = post_swap_child_env(BTreeMap::from([(HANDOFF_PID_ENV.into(), "12".into())]));
        assert_eq!(child[HANDOFF_PID_ENV], "12");
        assert!(is_post_swap_child(&child));
    }

    #[test]
    fn failed_launch_keeps_a_private_retry_file() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-handoff-{}", std::process::id()));
        fs::create_dir(&root)?;
        let retry = continue_update_in_fresh_interpreter(
            &root,
            Path::new("amateras"),
            &json!({"windows_gateway_resume":"ready"}),
            &[],
            |_| Err(io::ErrorKind::NotFound.into()),
        )?
        .unwrap_err();
        let file = Path::new(retry.command.last().unwrap());
        assert_eq!(
            continue_legacy_post_swap(file, &[], |request| {
                assert_eq!(request["windows_resume"], "ready");
                Ok(0)
            })?,
            0
        );
        assert!(!file.exists());
        fs::remove_dir_all(root)
    }
}
