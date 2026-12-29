//! Cleanup plans for registrations outside the user service manager.
use std::{io, path::Path, time::Duration};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Registration {
    SystemUnit,
    ScheduledTask,
    Startup,
    LegacyStartup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Disable,
    Stop,
    Remove,
    Reload,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleanup {
    pub removed: bool,
    pub skipped: Vec<Registration>,
    pub failures: Vec<(Registration, Action, i32)>,
}

/// A local adapter scoped to the exact home and registration. The adapter derives
/// service names, reads AMATERAS_HOME from the definition, and resolves path aliases.
/// Return an error on unreadable/ambiguous ownership and None only for an unpinned unit.
/// Recheck the approved identity before each operation. Never prompt for elevation.
pub trait CleanupHost {
    fn exists(&self, home: &Path, entry: Registration) -> io::Result<bool>;
    fn pinned_home(
        &self,
        home: &Path,
        entry: Registration,
    ) -> io::Result<Option<std::path::PathBuf>>;
    fn approved(&self, home: &Path, entry: Registration) -> bool;
    fn is_root(&self) -> bool;
    fn run(
        &mut self,
        home: &Path,
        entry: Registration,
        action: Action,
        timeout: Duration,
    ) -> io::Result<i32>;
}

pub fn owned_by_profile(profile_dir: &Path, pinned_home: Option<&Path>) -> bool {
    let Some(owner) = pinned_home else {
        return true;
    };
    if !owner.is_absolute() || !profile_dir.is_absolute() {
        return false;
    }
    match (owner.canonicalize(), profile_dir.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => owner == profile_dir,
    }
}

fn permitted(
    host: &impl CleanupHost,
    home: &Path,
    entry: Registration,
    result: &mut Cleanup,
) -> io::Result<bool> {
    if !home.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "absolute profile home required",
        ));
    }
    if !host.exists(home, entry)? {
        return Ok(false);
    }
    if !owned_by_profile(home, host.pinned_home(home, entry)?.as_deref())
        || (entry == Registration::SystemUnit && !host.is_root())
        || !host.approved(home, entry)
    {
        result.skipped.push(entry);
        return Ok(false);
    }
    Ok(true)
}

fn apply(
    host: &mut impl CleanupHost,
    home: &Path,
    entry: Registration,
    action: Action,
    result: &mut Cleanup,
) -> io::Result<()> {
    let status = host.run(home, entry, action, Duration::from_secs(30))?;
    if status != 0 {
        result.failures.push((entry, action, status));
    } else if action == Action::Remove {
        result.removed = true;
    }
    Ok(())
}

pub fn remove_system_systemd_unit(
    host: &mut impl CleanupHost,
    profile_dir: &Path,
) -> io::Result<Cleanup> {
    let mut result = Cleanup::default();
    let entry = Registration::SystemUnit;
    if permitted(host, profile_dir, entry, &mut result)? {
        // A failed stop must not let the unit resurrect a deleted profile on reboot.
        for action in [
            Action::Disable,
            Action::Stop,
            Action::Remove,
            Action::Reload,
        ] {
            apply(host, profile_dir, entry, action, &mut result)?;
        }
    }
    Ok(result)
}

pub fn remove_windows_task(host: &mut impl CleanupHost, profile_dir: &Path) -> io::Result<Cleanup> {
    let mut result = Cleanup::default();
    for entry in [
        Registration::ScheduledTask,
        Registration::Startup,
        Registration::LegacyStartup,
    ] {
        if permitted(host, profile_dir, entry, &mut result)? {
            apply(host, profile_dir, entry, Action::Remove, &mut result)?;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[derive(Default)]
    struct Fake {
        approved: bool,
        root: bool,
        owner: Option<PathBuf>,
        actions: Vec<(Registration, Action)>,
    }

    impl CleanupHost for Fake {
        fn exists(&self, _: &Path, _: Registration) -> io::Result<bool> {
            Ok(true)
        }

        fn pinned_home(&self, _: &Path, _: Registration) -> io::Result<Option<PathBuf>> {
            Ok(self.owner.clone())
        }

        fn approved(&self, _: &Path, _: Registration) -> bool {
            self.approved
        }

        fn is_root(&self) -> bool {
            self.root
        }

        fn run(
            &mut self,
            _: &Path,
            entry: Registration,
            action: Action,
            timeout: Duration,
        ) -> io::Result<i32> {
            assert_eq!(timeout, Duration::from_secs(30));
            self.actions.push((entry, action));
            Ok(
                if action == Action::Stop || entry == Registration::ScheduledTask {
                    1
                } else {
                    0
                },
            )
        }
    }

    #[test]
    fn requires_approval_privilege_and_matching_installation() -> io::Result<()> {
        let home = std::env::temp_dir();
        let mut host = Fake::default();
        assert!(!remove_windows_task(&mut host, &home)?.removed);
        host.approved = true;
        assert!(!remove_system_systemd_unit(&mut host, &home)?.removed);
        host.root = true;
        host.owner = Some(home.join("foreign"));
        assert!(!remove_system_systemd_unit(&mut host, &home)?.removed);
        assert!(host.actions.is_empty());
        host.owner = Some(home.clone());
        let result = remove_system_systemd_unit(&mut host, &home)?;
        assert!(result.removed);
        assert_eq!(
            result.failures,
            vec![(Registration::SystemUnit, Action::Stop, 1)]
        );
        assert_eq!(host.actions.len(), 4);
        assert_eq!(host.actions[3].1, Action::Reload);
        Ok(())
    }

    #[test]
    fn windows_login_cleanup_continues_after_failed_task_delete() -> io::Result<()> {
        let mut host = Fake {
            approved: true,
            ..Default::default()
        };
        let result = remove_windows_task(&mut host, &std::env::temp_dir())?;
        assert!(result.removed);
        assert_eq!(result.failures.len(), 1);
        assert_eq!(host.actions.len(), 3);
        Ok(())
    }
}
