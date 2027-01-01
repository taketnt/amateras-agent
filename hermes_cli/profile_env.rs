//! Local profile environment. No expansion, process mutation or credential forwarding.
use super::dotenv_parser::{decode_dotenv_bytes, parse_dotenv_text};
use super::profiles_run_elsewhere::home_runs_elsewhere;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

pub type Env = BTreeMap<String, String>;

pub fn is_global_env(name: &str) -> bool {
    let key = name.to_ascii_uppercase();
    if [
        "SECRET",
        "PASSWORD",
        "TOKEN",
        "API_KEY",
        "PRIVATE_KEY",
        "CREDENTIAL",
    ]
    .iter()
    .any(|k| key.contains(*k))
    {
        return false;
    }
    matches!(
        key.as_str(),
        "AMATERAS_MANAGED_DIR"
            | "AMATERAS_HOME"
            | "AMATERAS_INSTALL_STATE_DIR"
            | "GATEWAY_STATUS_REPORT_URL"
    ) || name.starts_with("AMATERAS_KANBAN_")
        || (name.starts_with("TERMINAL_")
            && !matches!(
                name,
                "TERMINAL_DOCKER_ENV" | "TERMINAL_SSH_KEY" | "TERMINAL_DOCKER_EXTRA_ARGS"
            ))
        || matches!(
            name,
            "AMATERAS_PROFILE"
                | "AMATERAS_GATEWAY_LOCK_DIR"
                | "AMATERAS_MAX_ITERATIONS"
                | "AMATERAS_API_TIMEOUT"
                | "AMATERAS_REDACT_SECRETS"
                | "_AMATERAS_GATEWAY"
                | "PATH"
                | "HOME"
                | "USER"
                | "LANG"
                | "LC_ALL"
                | "TZ"
                | "PWD"
                | "SHELL"
                | "TMPDIR"
                | "VIRTUAL_ENV"
                | "PYTHONPATH"
                | "SSL_CERT_FILE"
                | "API_SERVER_ENABLED"
                | "API_SERVER_HOST"
                | "API_SERVER_PORT"
                | "API_SERVER_CORS_ORIGINS"
                | "GATEWAY_RELAY_URL"
                | "GATEWAY_RELAY_ENDPOINT"
                | "GATEWAY_RELAY_ALLOW_DIRECT_PLATFORMS"
                | "GATEWAY_RELAY_PLATFORMS"
                | "GATEWAY_RELAY_BOT_IDS"
                | "GATEWAY_RELAY_ROUTE_KEYS"
                | "GATEWAY_RELAY_INSTANCE_ID"
                | "GATEWAY_RELAY_WAKE_URL"
                | "GATEWAY_RELAY_DISPLAY_NAME"
        )
}

pub fn global_env_snapshot(env: &Env, home: Option<&Path>) -> Env {
    let mut snap: Env = env
        .iter()
        .filter(|(k, _)| is_global_env(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Some(dir) = home {
        snap.retain(|k, _| !k.eq_ignore_ascii_case("AMATERAS_HOME"));
        snap.insert("AMATERAS_HOME".into(), dir.to_string_lossy().into_owned());
    }
    snap
}

pub fn is_process_home(home: &Path, pinned_launch_home: &Path) -> bool {
    home.canonicalize().is_ok_and(|p| p == pinned_launch_home)
}

#[derive(Default)]
struct Cache {
    generation: u64,
    entries: VecDeque<(PathBuf, Vec<u8>, Env)>,
}

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(Cache::default()));

pub fn env_file_generation() -> u64 {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).generation
}

pub fn invalidate_env_file_cache(path: Option<&Path>) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.generation = cache.generation.wrapping_add(1);
    cache
        .entries
        .retain(|(p, _, _)| path.is_some_and(|k| k != p.as_path()));
}

/// Only the local writer's overwrite check may inspect a marked home.
pub fn load_env_file(path: &Path, for_overwrite_check: bool) -> Env {
    let Some(home) = path.parent() else {
        return Env::new();
    };
    if !for_overwrite_check && home_runs_elsewhere(home) {
        return Env::new();
    }
    let raw = path
        .symlink_metadata()
        .ok()
        .filter(|st| st.is_file())
        .and_then(|_| std::fs::read(path).ok());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cached = cache
        .entries
        .iter()
        .position(|(p, _, _)| p.as_path() == path)
        .and_then(|i| cache.entries.remove(i));
    let Some(bytes) = raw else { return Env::new() };
    let values = match cached {
        Some((_, old, v)) if old == bytes => v,
        _ => parse_dotenv_text(&decode_dotenv_bytes(&bytes, false, false))
            .into_iter()
            .filter_map(|(k, v)| Some((k, v?)))
            .collect::<Env>(),
    };
    cache
        .entries
        .push_back((path.to_owned(), bytes, values.clone()));
    if cache.entries.len() > 64 {
        cache.entries.pop_front();
    }
    values
}

pub const ENV_FILE_CACHE_MAX: usize = 64;
pub const ENV_FILE_GENERATION: usize = 0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_profile_keys_and_replaces_launch_home() {
        let e = Env::from([
            ("AMATERAS_HOME".into(), "old".into()),
            ("API_SERVER_KEY".into(), "private".into()),
        ]);
        let snap = global_env_snapshot(&e, Some(Path::new("new")));
        assert_eq!(snap["AMATERAS_HOME"], "new");
        assert!(!snap.contains_key("API_SERVER_KEY"));
        assert!(!is_global_env("GATEWAY_RELAY_DELIVERY_KEY"));
        assert!(is_global_env("API_SERVER_HOST"));
    }
}
