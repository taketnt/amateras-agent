//! Content revision captured once for each loaded plugin.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::OnceLock,
};

fn source(name: &str) -> bool {
    name.ends_with(".py")
        || matches!(
            name,
            "plugin.yaml" | "plugin.yml" | "manifest.json" | "pyproject.toml"
        )
}

fn body_hash(path: &Path) -> io::Result<Option<Sha256>> {
    let status = path.symlink_metadata()?;
    let mut hash = Sha256::new();
    if status.is_symlink() {
        hash.update(b"link:");
        hash.update(fs::read_link(path)?.as_os_str().as_encoded_bytes());
    } else if status.is_file() {
        let mut file = File::open(path)?;
        if !file.metadata()?.is_file() || path.symlink_metadata()?.is_symlink() {
            return Ok(None);
        }
        let mut buffer = [0; 16384];
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
    } else {
        return Ok(None);
    }
    Ok(Some(hash))
}

// Unix decoders preserve undecodable bytes as U+DC80..U+DCFF in revision paths.
// The link payload itself still uses the original filesystem bytes.
fn revision_name(name: &std::ffi::OsStr) -> std::borrow::Cow<'_, [u8]> {
    let bytes = name.as_encoded_bytes();
    #[cfg(unix)]
    if name.to_str().is_none() {
        let mut encoded = Vec::with_capacity(bytes.len());
        for chunk in bytes.utf8_chunks() {
            encoded.extend_from_slice(chunk.valid().as_bytes());
            for &byte in chunk.invalid() {
                encoded.extend_from_slice(&[0xed, 0xb0 | (byte >> 6), 0x80 | (byte & 63)]);
            }
        }
        return std::borrow::Cow::Owned(encoded);
    }
    std::borrow::Cow::Borrowed(bytes)
}

pub fn source_digest(root: &Path) -> String {
    let mut hash = Sha256::new();
    if let Ok(base) = root.canonicalize() {
        let mut pending = vec![base.clone()];
        while let Some(dir) = pending.pop() {
            if dir.is_symlink() {
                continue;
            }
            let Ok(entries) = dir.read_dir() else {
                continue;
            };
            let mut dirs = Vec::new();
            let mut links = Vec::new();
            let mut files = Vec::new();
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if path.is_dir() {
                    if name.starts_with('.') || matches!(&*name, "__pycache__" | "node_modules") {
                        continue;
                    }
                    if path.is_symlink() {
                        links.push(path);
                    } else {
                        dirs.push(path);
                    }
                } else if source(&name) {
                    files.push(path);
                }
            }
            let compare = |a: &PathBuf, b: &PathBuf| {
                revision_name(a.file_name().unwrap()).cmp(&revision_name(b.file_name().unwrap()))
            };
            dirs.sort_by(compare);
            pending.extend(dirs.into_iter().rev());
            links.sort_by(compare);
            files.sort_by(compare);
            for path in links.into_iter().chain(files) {
                let Ok(Some(body)) = body_hash(&path) else {
                    continue;
                };
                let Ok(rel) = path.strip_prefix(&base) else {
                    continue;
                };
                for (i, component) in rel.iter().enumerate() {
                    if i > 0 {
                        hash.update(b"/");
                    }
                    hash.update(revision_name(component));
                }
                hash.update([0]);
                hash.update(body.finalize());
            }
        }
    }
    format!("{:x}", hash.finalize())[..16].into()
}

#[derive(Default)]
pub struct LoadedPlugin {
    pub version: String,
    pub path: Option<PathBuf>,
    pub revision: OnceLock<String>,
}

pub fn plugin_revision(loaded: Option<&LoadedPlugin>) -> &str {
    let Some(plugin) = loaded else {
        return "";
    };
    plugin.revision.get_or_init(|| {
        let digest = plugin
            .path
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .map(source_digest)
            .unwrap_or_default();
        format!("{}:{digest}", plugin.version)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "amateras-revision-{}-{}-{}",
            std::process::id(),
            crate::cron::jobs_time::now_epoch(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }
    #[cfg(unix)]
    #[test]
    fn undecodable_bytes_preserve_distinct_revision_names() {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"x\xff.py");
        assert_eq!(revision_name(name).as_ref(), b"x\xed\xb3\xbf.py");
        assert!(revision_name(name) < revision_name(std::ffi::OsStr::new("x\u{e000}.py")));
    }

    #[test]
    fn loaded_revision_does_not_follow_later_changes() -> io::Result<()> {
        let root = fixture();
        fs::create_dir(&root)?;
        let plugin = LoadedPlugin {
            version: "1".into(),
            path: Some(root.clone()),
            ..Default::default()
        };
        assert_eq!(plugin_revision(None), "");
        assert_eq!(plugin_revision(Some(&plugin)), "1:e3b0c44298fc1c14");
        fs::create_dir(root.join(".hidden"))?;
        fs::write(root.join(".hidden/skip.py"), "ignored")?;
        fs::write(root.join("README.md"), "ignored")?;
        assert_eq!(source_digest(&root), "e3b0c44298fc1c14");
        fs::write(root.join("plugin.yaml"), "name: demo")?;
        let before = source_digest(&root);
        fs::write(root.join("plugin.yaml"), "name: demo")?;
        assert_eq!(source_digest(&root), before);
        fs::write(root.join("entry.py"), "value = 1")?;
        assert_ne!(source_digest(&root), before);
        assert_eq!(plugin_revision(Some(&plugin)), "1:e3b0c44298fc1c14");
        fs::remove_dir_all(root)
    }

    #[cfg(unix)]
    #[test]
    fn link_target_name_matters_but_contents_do_not() -> io::Result<()> {
        let root = fixture();
        fs::create_dir(&root)?;
        let plugin = root.join("plugin");
        fs::create_dir(&plugin)?;
        fs::write(root.join("one"), "original")?;
        let path = plugin.join("module.py");
        std::os::unix::fs::symlink("../one", &path)?;
        let before = source_digest(&plugin);
        fs::write(root.join("one"), "changed")?;
        assert_eq!(source_digest(&plugin), before);
        fs::remove_file(&path)?;
        std::os::unix::fs::symlink("../two", &path)?;
        assert_ne!(source_digest(&plugin), before);
        fs::remove_dir_all(root)
    }
}
