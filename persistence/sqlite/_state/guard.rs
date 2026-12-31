//! Test isolation and diagnostics for storage initialization.
use super::common::canonical;
use std::{
    env,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};
pub const STATE_DB_GUARD_BYPASS_ENV: &str = "AMATERAS_STATE_DB_GUARD_BYPASS";
pub const TEST_ISOLATION_MARKER_ENV: &str = "AMATERAS_TEST_ISOLATION";
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
pub fn set_last_init_error(value: Option<String>) {
    *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = value;
}
pub fn get_last_init_error() -> Option<String> {
    LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
pub fn real_platform_state_root() -> Option<PathBuf> {
    #[cfg(windows)]
    let root = env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData/Local")))?
        .join("amateras");
    #[cfg(not(windows))]
    let root = PathBuf::from(env::var_os("HOME").filter(|v| !v.is_empty())?).join(".amateras");
    Some(canonical(&root))
}
pub fn is_production_state_db(file: &Path, root: &Path) -> bool {
    let file = canonical(file);
    let root = canonical(root);
    if file.parent() == Some(root.as_path()) {
        return true;
    }
    file.strip_prefix(&root)
        .is_ok_and(|p| p.components().count() == 3 && p.starts_with("profiles"))
}
fn test_runner(args: &[String]) -> bool {
    let names = args
        .iter()
        .map(|arg| {
            arg.trim_matches(['"', '\''])
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
        })
        .collect::<Vec<_>>();
    names.iter().any(|s| {
        matches!(
            s.as_str(),
            "pytest"
                | "py.test"
                | "pytest.exe"
                | "py.test.exe"
                | "cargo-nextest"
                | "cargo-nextest.exe"
        )
    }) || names.first().is_some_and(|n| {
        n.starts_with("python")
            && names
                .iter()
                .skip(1)
                .find(|a| !a.starts_with('-'))
                .is_some_and(|a| a == "run_tests_parallel.py")
            || matches!(n.as_str(), "cargo" | "cargo.exe")
                && names.iter().skip(1).any(|v| v == "test")
    })
}
fn test_ancestor() -> bool {
    let mut pid = std::process::id();
    for _ in 0..64 {
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            break;
        };
        let Some(parent) = status
            .lines()
            .find_map(|l| l.strip_prefix("PPid:")?.trim().parse::<u32>().ok())
        else {
            break;
        };
        if parent <= 1 || parent == pid {
            break;
        }
        if super::holders::read_proc_argv(parent).is_some_and(|a| test_runner(&a)) {
            return true;
        }
        pid = parent;
    }
    false
}
pub fn in_test_context() -> bool {
    static ANCESTOR: OnceLock<bool> = OnceLock::new();
    cfg!(test)
        || [
            "PYTEST_CURRENT_TEST",
            "PYTEST_VERSION",
            "NEXTEST_RUN_ID",
            TEST_ISOLATION_MARKER_ENV,
        ]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|s| !s.is_empty()))
        || *ANCESTOR.get_or_init(test_ancestor)
}
pub fn check_test_isolation(path: &Path) -> std::io::Result<()> {
    if in_test_context()
        && env::var(STATE_DB_GUARD_BYPASS_ENV).as_deref() != Ok("1")
        && real_platform_state_root().is_some_and(|root| is_production_state_db(path, &root))
    {
        let msg = "Refusing to open the production Amateras database during tests";
        set_last_init_error(Some(msg.into()));
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            msg,
        ));
    }
    Ok(())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("LOCALAPPDATA", InputType::Text, None)]
};
