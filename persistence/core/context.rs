//! Profile identity uses the canonical directory, independent of its display name.
use std::{
    env, fs,
    hash::{Hash, Hasher},
    io,
    path::{Component, Path, PathBuf},
};

pub(crate) fn canonical_dir(path: &Path) -> io::Result<PathBuf> {
    let path = if let Ok(tail) = path.strip_prefix("~") {
        let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "home directory unavailable"))?;
        home.join(tail)
    } else {
        env::current_dir()?.join(path)
    };
    // Resolve existing ancestors first, including symlinks before a parent component.
    let mut resolved = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                resolved.push(name);
                match fs::canonicalize(&resolved) {
                    Ok(real) => resolved = real,
                    Err(e)
                        if e.kind() == io::ErrorKind::NotFound
                            && fs::symlink_metadata(&resolved).is_err() => {}
                    Err(e) => return Err(e),
                }
            }
            other => resolved.push(other),
        }
    }
    Ok(resolved)
}
fn key(p: &Path) -> io::Result<String> {
    let s = p
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "profile path must be UTF-8"))?;
    Ok(if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else {
        s.to_owned()
    })
}
pub fn canonical_home_key(path: &Path) -> io::Result<String> {
    key(&canonical_dir(path)?)
}
#[derive(Debug, Clone)]
pub struct ProfileScope {
    profile_dir: PathBuf,
    name: String,
    amateras_home_key: String,
}
impl ProfileScope {
    pub fn new(dir: &Path, name: &str) -> io::Result<Self> {
        Self::from_canonical(canonical_dir_checked(dir)?, name)
    }
    pub fn from_canonical(profile_dir: PathBuf, name: &str) -> io::Result<Self> {
        if name.is_empty() || profile_dir.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "profile directory and name must be non-empty",
            ));
        }
        Ok(Self {
            amateras_home_key: key(&profile_dir)?,
            profile_dir,
            name: name.into(),
        })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn profile_dir(&self) -> &Path {
        &self.profile_dir
    }
    pub fn amateras_home_key(&self) -> &str {
        &self.amateras_home_key
    }
}
fn canonical_dir_checked(dir: &Path) -> io::Result<PathBuf> {
    if dir.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty profile directory",
        ));
    }
    canonical_dir(dir)
}
impl PartialEq for ProfileScope {
    fn eq(&self, other: &Self) -> bool {
        self.amateras_home_key == other.amateras_home_key
    }
}
impl Eq for ProfileScope {}
impl Hash for ProfileScope {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.amateras_home_key.hash(state)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_ignores_name_and_uncreated_components() {
        assert!(ProfileScope::new(Path::new(""), "name").is_err());
        let a = ProfileScope::new(Path::new("not-created/../one"), "main").unwrap();
        let b = ProfileScope::new(Path::new("one"), "alias").unwrap();
        assert_eq!(a, b);
        assert_eq!(std::collections::HashSet::from([a, b]).len(), 1);
    }
    #[cfg(unix)]
    #[test]
    fn alias_change_is_observed() {
        use std::os::unix::fs::symlink;
        let root = env::temp_dir().join(format!("amateras-profile-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let link = root.join("alias");
        for name in ["first", "second"] {
            let dest = root.join(name);
            fs::create_dir(&dest).unwrap();
            symlink(&dest, &link).unwrap();
            assert_eq!(
                canonical_home_key(&link.join("future")).unwrap(),
                canonical_home_key(&dest.join("future")).unwrap()
            );
            fs::remove_file(&link).unwrap()
        }
        fs::remove_dir_all(root).unwrap()
    }
}
