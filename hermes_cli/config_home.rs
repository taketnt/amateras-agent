//! Directory initialization for the active Amateras home, without a database open.
use super::config_issues::ConfigIssue;
use std::{
    collections::BTreeSet,
    fmt, fs, io,
    path::{Component, Path, PathBuf},
};

pub const MANAGED_REQUIRED_SUBDIRS: &[&str] = &["cron", "sessions", "logs", "memories"];

#[derive(Debug)]
pub struct HomeInitializationError {
    pub path: PathBuf,
    pub reason: io::Error,
    links: Vec<String>,
}

impl fmt::Display for HomeInitializationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Cannot initialize Amateras directory {}: {}. ",
            self.path.display(),
            self.reason
        )?;
        if !self.links.is_empty() {
            write!(f, "Directory links: {}. ", self.links.join("; "))?;
        }
        write!(
            f,
            "Check mount availability, link targets and directory permissions."
        )
    }
}

impl std::error::Error for HomeInitializationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.reason)
    }
}

fn failure(path: &Path, reason: io::Error) -> HomeInitializationError {
    let mut links: Vec<_> = path
        .ancestors()
        .filter_map(|p| {
            fs::read_link(p)
                .ok()
                .map(|target| format!("{} -> {}", p.display(), target.display()))
        })
        .collect();
    links.reverse();
    HomeInitializationError {
        path: path.into(),
        reason,
        links,
    }
}

fn missing(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, message)
}

fn named_profile(home: &Path) -> io::Result<bool> {
    let Some(parent) = home.parent().filter(|p| p.ends_with("profiles")) else {
        return Ok(false);
    };
    let name = home
        .file_name()
        .ok_or_else(|| missing("missing profile name"))?;
    if !home.is_dir() || parent.join(".deleted").join(name).try_exists()? {
        return Err(missing(
            "named profile home does not exist; create the profile explicitly",
        ));
    }
    Ok(true)
}

fn ensure_directory(home: &Path, path: &Path, create: bool, secure: bool) -> io::Result<()> {
    let mut linked = false;
    for part in path.ancestors() {
        if part.is_symlink() {
            if !part.is_dir() {
                return Err(missing("directory link is unavailable"));
            }
            linked |= part.starts_with(home);
        }
    }
    let named = named_profile(home)?;
    if create && !path.is_dir() {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(if secure { 0o700 } else { 0o770 });
        }
        if path == home && !named {
            builder.recursive(true).create(path)?;
        } else {
            // Never recreate a profile removed between the liveness check and mkdir.
            let mut current = home.to_owned();
            for part in path
                .strip_prefix(home)
                .map_err(|_| missing("outside home"))?
            {
                current.push(part);
                if !current.is_dir() {
                    match builder.create(&current) {
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && current.is_dir() => {}
                        other => other?,
                    }
                }
            }
        }
    }
    if !path.is_dir() {
        return Err(missing("required directory does not exist"));
    }
    if secure && !linked {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::env::var("AMATERAS_HOME_MODE")
                .ok()
                .and_then(|v| u32::from_str_radix(v.trim(), 8).ok())
                .filter(|v| *v <= 0o777)
                .unwrap_or(0o700);
            fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

pub fn initialize_home(
    home: &Path,
    subdirs: &[&str],
    ensured: &mut BTreeSet<PathBuf>,
    managed: bool,
    ensure_soul: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), HomeInitializationError> {
    let required = if managed {
        MANAGED_REQUIRED_SUBDIRS
    } else {
        subdirs
    };
    if !home.is_absolute()
        || home.parent().is_none()
        || home.components().any(|part| part == Component::ParentDir)
        || required.iter().any(|s| {
            s.is_empty()
                || Path::new(s)
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_)))
        })
    {
        return Err(failure(
            home,
            io::Error::new(io::ErrorKind::InvalidInput, "invalid home path"),
        ));
    }
    let ensure = |path: &Path, create, secure| {
        ensure_directory(home, path, create, secure).map_err(|e| failure(path, e))
    };
    ensure(home, !managed, !managed)?;
    for dir in required {
        ensure(&home.join(dir), !managed, !managed)?;
    }
    if managed {
        ensure(&home.join("logs/curator"), true, false)?;
    }
    ensure_soul(home).map_err(|e| failure(home, e))?;
    let resolved = home.canonicalize().map_err(|e| failure(home, e))?;
    ensured.insert(home.to_owned());
    ensured.insert(resolved);
    Ok(())
}

pub fn config_load_issue(error: &(dyn std::error::Error + 'static)) -> ConfigIssue {
    let storage = error.is::<HomeInitializationError>() || error.is::<io::Error>();
    let (message, hint) = if storage {
        (
            format!("Amateras storage is unavailable: {error}"),
            "Check the reported path, link target, mount and permissions. Keep config.yaml unchanged.",
        )
    } else {
        (
            "Could not load config.yaml".into(),
            "Run 'amateras setup' to create a valid config",
        )
    };
    ConfigIssue {
        severity: "error".into(),
        message,
        hint: hint.into(),
    }
}

crate::native::failure::named! {
    @ HomeInitializationError: ["RuntimeError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_profiles_and_managed_dirs_are_not_seeded() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-home-{}", std::process::id()));
        fs::create_dir(&root)?;
        let mut seen = BTreeSet::new();
        let profile = root.join("profiles/gone");
        let error = initialize_home(&profile, &[], &mut seen, false, |_| Ok(())).unwrap_err();
        assert!(config_load_issue(&error).message.contains("storage"));
        assert!(!profile.exists());
        assert!(initialize_home(&root, &[], &mut seen, true, |_| Ok(())).is_err());
        assert!(!root.join("cron").exists());
        assert!(seen.is_empty());
        for subdir in MANAGED_REQUIRED_SUBDIRS {
            fs::create_dir(root.join(subdir))?;
        }
        initialize_home(&root, &[], &mut seen, true, |_| Ok(())).unwrap();
        assert!(root.join("logs/curator").is_dir());
        assert!(seen.contains(&root));
        assert!(!root.join("state.db").exists());
        fs::remove_dir_all(root)
    }

    #[cfg(unix)]
    #[test]
    fn broken_mount_remains_a_link() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-mount-{}", std::process::id()));
        fs::create_dir(&root)?;
        let link = root.join("logs");
        std::os::unix::fs::symlink("missing", &link)?;
        let error =
            initialize_home(&root, &["logs"], &mut BTreeSet::new(), false, |_| Ok(())).unwrap_err();
        assert!(error.to_string().contains(" -> missing"));
        assert!(link.is_symlink());
        assert!(!root.join("missing").exists());
        fs::remove_dir_all(root)
    }
}
