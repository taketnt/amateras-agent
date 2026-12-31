//! Refresh only service definitions owned by the checkout being updated.
//! All profile paths are passed explicitly to avoid changing AMATERAS_HOME.
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub const FOLLOWUP_STEP: &str = "launch_files";
pub const RETRY: &str = "Retry with amateras update or amateras gateway restart";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Windows,
    Launchd,
    SystemdUser,
    SystemdSystem,
}

pub fn refresher(platform: &str, systemd: bool) -> Option<Kind> {
    match platform {
        "win32" | "windows" => Some(Kind::Windows),
        "darwin" | "macos" => Some(Kind::Launchd),
        _ if systemd => Some(Kind::SystemdUser),
        _ => None,
    }
}

pub struct Fleet {
    pub scope: BTreeSet<PathBuf>,
    pub profiles: Vec<(String, PathBuf)>,
    pub invoking_home: PathBuf,
    pub root_user: bool,
}

pub trait LaunchHost {
    fn fleet(&self) -> Result<Fleet, String>;
    fn foreign_checkout(&self, kind: Kind, home: &Path) -> Result<Option<PathBuf>, String>;
    fn windows_installed_and_stale(&self, home: &Path) -> Result<bool, String>;
    fn refresh_if_needed(&mut self, kind: Kind, home: &Path) -> Result<(), String>;
    fn skipped(&mut self, kind: Kind, home: &Path, checkout: &Path);
    fn followup(&mut self, step: &str, detail: &str, retry: &str);
}

fn refresh(host: &mut impl LaunchHost, kind: Kind, home: &Path) -> Result<(), String> {
    if kind == Kind::Windows {
        if !host.windows_installed_and_stale(home)? {
            return Ok(());
        }
    } else if let Some(other) = host.foreign_checkout(kind, home)? {
        host.skipped(kind, home, &other);
        return Ok(());
    }
    host.refresh_if_needed(kind, home)
}

pub fn refresh_launch_files(host: &mut impl LaunchHost, platform: &str, systemd: bool) {
    let Some(kind) = refresher(platform, systemd) else {
        return;
    };
    let fleet = match host.fleet() {
        Ok(fleet) => fleet,
        Err(error) => {
            host.followup(FOLLOWUP_STEP, &error, RETRY);
            return;
        }
    };
    for (name, home) in &fleet.profiles {
        let resolved = match home.canonicalize() {
            Ok(path) => path,
            Err(e) => {
                host.followup(FOLLOWUP_STEP, &format!("{kind:?} for {name}: {e}"), RETRY);
                continue;
            }
        };
        if fleet.scope.contains(&resolved) {
            if let Err(e) = refresh(host, kind, &resolved) {
                host.followup(FOLLOWUP_STEP, &format!("{kind:?} for {name}: {e}"), RETRY);
            }
        }
    }
    if kind == Kind::SystemdUser && fleet.root_user {
        if let Err(e) = refresh(host, Kind::SystemdSystem, &fleet.invoking_home) {
            host.followup(FOLLOWUP_STEP, &format!("systemd system unit: {e}"), RETRY);
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Host {
        calls: Vec<Kind>,
        failures: usize,
        skipped: usize,
    }

    impl LaunchHost for Host {
        fn fleet(&self) -> Result<Fleet, String> {
            let home = std::env::temp_dir().canonicalize().unwrap();
            Ok(Fleet {
                scope: BTreeSet::from([home.clone()]),
                profiles: vec![("local".into(), home.clone())],
                invoking_home: home,
                root_user: true,
            })
        }
        fn foreign_checkout(&self, kind: Kind, _: &Path) -> Result<Option<PathBuf>, String> {
            Ok((kind == Kind::Launchd).then(|| PathBuf::from("other")))
        }
        fn windows_installed_and_stale(&self, _: &Path) -> Result<bool, String> {
            Ok(false)
        }
        fn refresh_if_needed(&mut self, kind: Kind, _: &Path) -> Result<(), String> {
            self.calls.push(kind);
            if kind == Kind::SystemdUser {
                Err("busy".into())
            } else {
                Ok(())
            }
        }
        fn skipped(&mut self, _: Kind, _: &Path, _: &Path) {
            self.skipped += 1;
        }
        fn followup(&mut self, step: &str, _: &str, _: &str) {
            assert_eq!(step, FOLLOWUP_STEP);
            self.failures += 1;
        }
    }

    #[test]
    fn isolated_failures_foreign_checkouts_and_current_windows_launchers() {
        let mut host = Host::default();
        for platform in ["darwin", "win32", "linux"] {
            refresh_launch_files(&mut host, platform, true);
        }
        assert_eq!(host.calls, [Kind::SystemdUser, Kind::SystemdSystem]);
        assert_eq!((host.failures, host.skipped), (1, 1));
    }
}
