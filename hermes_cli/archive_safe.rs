//! Archive entries are validated before writing to a caller-owned private staging area.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unsafe archive entry")
}

pub fn normalize_archive_parts(name: &str) -> io::Result<Vec<&str>> {
    if name.starts_with(['/', '\\']) || name.chars().any(char::is_control) {
        return Err(invalid());
    }
    let mut parts = Vec::new();
    for part in name
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
    {
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if part == ".."
            || part.contains(':')
            || part.ends_with([' ', '.'])
            || matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
        {
            return Err(invalid());
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err(invalid());
    }
    Ok(parts)
}

pub fn archive_parts_or_empty(name: &str) -> Vec<&str> {
    normalize_archive_parts(name).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Link,
    Other,
}

#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
}

pub fn archive_root_dirs(entries: &[Member]) -> io::Result<BTreeSet<String>> {
    let mut roots = BTreeSet::new();
    for entry in entries {
        let parts = normalize_archive_parts(&entry.name)?;
        if parts.len() > 1 || entry.kind == Kind::Directory {
            roots.insert(parts[0].into());
        }
    }
    Ok(roots)
}

pub fn validate(entries: &[Member], limit: u64) -> io::Result<Vec<String>> {
    let mut index = BTreeMap::new();
    let mut parents = BTreeSet::new();
    let mut bytes = 0u64;
    let mut paths = Vec::new();
    for entry in entries {
        let parts = normalize_archive_parts(&entry.name)?;
        bytes = bytes.checked_add(entry.size).ok_or_else(invalid)?;
        if bytes > limit
            || !matches!(entry.kind, Kind::File | Kind::Directory)
            || (entry.kind == Kind::Directory && entry.size != 0)
        {
            return Err(invalid());
        }
        let rel = parts.join("/");
        let key = rel.to_lowercase();
        for (pos, _) in key.match_indices('/') {
            if index.get(&key[..pos]) == Some(&Kind::File) {
                return Err(invalid());
            }
            parents.insert(key[..pos].to_owned());
        }
        if (entry.kind == Kind::File && parents.contains(&key))
            || index.insert(key, entry.kind).is_some()
        {
            return Err(invalid());
        }
        paths.push(rel);
    }
    Ok(paths)
}

pub(super) fn stage_path(root: &Path, name: &str, directory: bool) -> io::Result<PathBuf> {
    if !root.is_absolute() || !root.is_dir() || root.canonicalize()? != root {
        return Err(invalid());
    }
    let parts = normalize_archive_parts(name)?;
    let mut current = root.to_owned();
    for (i, part) in parts.iter().enumerate() {
        current.push(part);
        if i + 1 == parts.len() && !directory {
            break;
        }
        match fs::create_dir(&current) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        if !current.symlink_metadata()?.is_dir() || current.canonicalize()? != current {
            return Err(invalid());
        }
    }
    Ok(current)
}

pub(super) fn stage_bytes(root: &Path, name: &str, data: &[u8]) -> io::Result<PathBuf> {
    let dst = stage_path(root, name, false)?;
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut out = opts.open(&dst)?;
    out.write_all(data)?;
    out.sync_all()?;
    Ok(dst)
}

pub fn write_staged_archive_file(staged: &Path, rel: &str, content: &str) -> io::Result<PathBuf> {
    stage_bytes(staged, rel, content.as_bytes())
}

/// The host decodes and bounds each member using its validated index and size.
/// Destination must be a fresh private directory under an exclusive staging lease.
pub fn safe_extract_targz(
    entries: &[Member],
    destination: &Path,
    limit: u64,
    mut decode: impl FnMut(usize, u64) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    let paths = validate(entries, limit)?;
    for (i, (entry, rel)) in entries.iter().zip(paths).enumerate() {
        if entry.kind == Kind::Directory {
            stage_path(destination, &rel, true)?;
        } else {
            let data = decode(i, entry.size)?;
            if data.len() as u64 != entry.size {
                return Err(invalid());
            }
            stage_bytes(destination, &rel, &data)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_aliases_and_prefix_collisions() {
        for name in [
            "../x",
            r"folder\..\x",
            "./D:/x",
            "a/NUL.txt",
            "//server/share",
            "./",
        ] {
            assert!(normalize_archive_parts(name).is_err());
        }
        let file = |s: &str| Member {
            name: s.into(),
            kind: Kind::File,
            size: 2,
        };
        assert!(validate(&[file("a/b"), file("A")], 4).is_err());
        assert!(validate(&[file("x"), file("./x")], 4).is_err());
        assert!(validate(&[file("a")], 1).is_err());
        assert_eq!(normalize_archive_parts("./a//b").unwrap(), ["a", "b"]);
    }
}
