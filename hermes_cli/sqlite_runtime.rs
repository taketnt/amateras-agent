//! SQLite engine metadata from the linked library or a trusted interpreter probe.
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub type Version = (u32, u32, u32);

pub fn version_tuple(parts: &[u32]) -> Version {
    let component = |i: usize| parts.get(i).copied().unwrap_or_default();
    (component(0), component(1), component(2))
}

pub fn is_sqlite_wal_reset_vulnerable(parts: &[u32]) -> bool {
    crate::sqlite_support::is_sqlite_wal_reset_vulnerable(version_tuple(parts))
}

#[derive(Debug, PartialEq)]
pub struct SQLiteRuntimeInfo {
    pub executable: PathBuf,
    pub base_prefix: PathBuf,
    pub python_version: Version,
    pub sqlite_version: Version,
    pub sqlite_version_string: String,
    pub sqlite_source_id: String,
}

impl SQLiteRuntimeInfo {
    pub fn wal_reset_vulnerable(&self) -> bool {
        crate::sqlite_support::is_sqlite_wal_reset_vulnerable(self.sqlite_version)
    }
}

pub fn isolated_interpreter_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut result = env.clone();
    for key in [
        "CONDA_DEFAULT_ENV",
        "CONDA_PREFIX",
        "PYTHONHOME",
        "PYTHONPATH",
        "UV_PROJECT_ENVIRONMENT",
        "UV_PYTHON",
        "VIRTUAL_ENV",
    ] {
        result.remove(key);
    }
    result
}

fn parse_version(v: &Value) -> Option<Version> {
    let parts = v
        .as_array()?
        .iter()
        .map(|v| {
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .or_else(|| v.as_str()?.parse().ok())
        })
        .collect::<Option<Vec<_>>>()?;
    Some(version_tuple(&parts))
}

pub fn parse_probe(stdout: &[u8]) -> Option<SQLiteRuntimeInfo> {
    let v: Value = serde_json::from_slice(stdout).ok()?;
    Some(SQLiteRuntimeInfo {
        executable: v["executable"].as_str()?.into(),
        base_prefix: v["base_prefix"].as_str()?.into(),
        python_version: parse_version(&v["python_version"])?,
        sqlite_version: parse_version(&v["sqlite_version"])?,
        sqlite_version_string: v["sqlite_version_string"].as_str()?.into(),
        sqlite_source_id: v["sqlite_source_id"].as_str().unwrap_or_default().into(),
    })
}

/// Only an authorized caller can provide an isolated interpreter invocation.
/// The environment supplied to this function must already be a public allowlist.
pub fn probe_sqlite_runtime(
    python: &Path,
    timeout: Duration,
    env: &BTreeMap<String, String>,
    probe: impl FnOnce(&Path, Duration, &BTreeMap<String, String>) -> Option<(i32, Vec<u8>)>,
) -> Option<SQLiteRuntimeInfo> {
    if timeout.is_zero() {
        return None;
    }
    let (status, stdout) = probe(python, timeout, &isolated_interpreter_env(env))?;
    if status != 0 {
        return None;
    }
    parse_probe(&stdout)
}

pub fn linked_sqlite() -> rusqlite::Result<(String, String)> {
    rusqlite::Connection::open_in_memory()?.query_row(
        "SELECT sqlite_version(), sqlite_source_id()",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

crate::native::inputs::fields! {
    Payload {
        sqlite_source_id => "",
    }
}

crate::native::inputs::required! {
    Payload {
        base_prefix,
        executable,
        python_version,
        sqlite_version,
        sqlite_version_string,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_boundaries_and_backports() {
        assert_eq!(version_tuple(&[3, 6]), (3, 6, 0));
        for parts in [[3, 6, 99], [3, 44, 6], [3, 50, 7], [3, 51, 3]] {
            assert!(!is_sqlite_wal_reset_vulnerable(&parts));
        }
        for parts in [[3, 7, 0], [3, 45, 0], [3, 51, 2]] {
            assert!(is_sqlite_wal_reset_vulnerable(&parts));
        }
        assert_eq!(linked_sqlite().unwrap().0, rusqlite::version());
    }

    #[test]
    fn isolated_probe_rejects_failed_processes() {
        let env = BTreeMap::from([("PYTHONHOME".into(), "old".into())]);
        let info = probe_sqlite_runtime(
            Path::new("python"),
            Duration::from_secs(30),
            &env,
            |_, _, e| {
                assert!(e.is_empty());
                Some((1, vec![]))
            },
        );
        assert!(info.is_none());
        assert!(parse_probe(b"{}").is_none());
    }
}
