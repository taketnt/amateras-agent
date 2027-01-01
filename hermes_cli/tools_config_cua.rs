//! Inspect an explicitly selected local computer-use driver without installing it.
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

pub fn cua_driver_cmd() -> String {
    std::env::var("AMATERAS_CUA_DRIVER_CMD")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "cua-driver".into())
}

pub fn cua_version_summary(raw: &str, limit: usize) -> String {
    raw.lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .chars()
        .take(limit)
        .collect()
}

#[derive(Default)]
pub struct ContractCache {
    entry: Option<(PathBuf, SystemTime, u64, Instant, Value)>,
}

impl ContractCache {
    /// Cache display status only. Launch must verify the binary again.
    pub fn status(
        &mut self,
        binary: Option<&Path>,
        now: Instant,
        inspect: impl FnOnce(Option<&Path>) -> Value,
    ) -> Value {
        let Some(path) = binary else {
            return inspect(None);
        };
        let Some((modified, size)) = fs::metadata(path)
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| Some((m.modified().ok()?, m.len())))
        else {
            self.entry = None;
            return inspect(binary);
        };
        if let Some((prev, stamp, len, checked, state)) = &self.entry {
            if prev == path
                && *stamp == modified
                && *len == size
                && now
                    .checked_duration_since(*checked)
                    .is_some_and(|d| d < Duration::from_secs(30))
            {
                return state.clone();
            }
        }
        let state = inspect(binary);
        self.entry = Some((path.to_owned(), modified, size, now, state.clone()));
        state
    }
}

pub fn cua_driver_install_ready(
    state: &Value,
    platform: &str,
    config: &Value,
    app_found: bool,
    registered: bool,
) -> bool {
    state["ready"] == true
        && match platform {
            "darwin" | "macos" => app_found,
            "win32" | "windows" => registered || config["computer_use"]["autostart"] != true,
            _ => true,
        }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_CUA_DRIVER_CMD", InputType::Text, None)]
};

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        ready,
    }
}

crate::native::inputs::required! {
    Cache {
        state,
    }
    State {
        binary,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cache {
        checked_at => 0.0,
        fingerprint,
    }
    Contract {
        ready,
        reason || "unknown error",
        version || "unknown version",
    }
}

crate::native::inputs::checks! {
    Contract {
        has_ready ["ready"] truthy,
    }
    State {
        has_ready ["ready"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_logon_task_only_matters_after_opt_in() {
        let ready = json!({"ready":true});
        assert!(cua_driver_install_ready(
            &ready,
            "windows",
            &json!({}),
            false,
            false
        ));
        let opt_in = json!({"computer_use":{"autostart":true}});
        assert!(!cua_driver_install_ready(
            &ready, "windows", &opt_in, false, false
        ));
        assert!(!cua_driver_install_ready(
            &ready, "macos", &opt_in, false, true
        ));
        assert_eq!(cua_version_summary("\n  1.2.3\nmore", 3), "1.2");
    }

    #[test]
    fn exact_thirty_second_boundary_expires() {
        let binary = std::env::current_exe().unwrap();
        let mut cache = ContractCache::default();
        let start = Instant::now();
        cache.status(Some(&binary), start, |_| json!(1));
        assert_eq!(
            cache.status(Some(&binary), start + Duration::from_secs(29), |_| panic!()),
            1
        );
        assert_eq!(
            cache.status(Some(&binary), start + Duration::from_secs(30), |_| json!(2)),
            2
        );
    }
}
