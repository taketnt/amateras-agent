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
            dirs.sort();
            pending.extend(dirs.into_iter().rev());
            links.sort();
            files.sort();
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
                    hash.update(component.as_encoded_bytes());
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

    #[test]
    fn loaded_revision_does_not_follow_later_changes() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("amateras-revision-{}", std::process::id()));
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
        let root = std::env::temp_dir().join(format!("amateras-links-{}", std::process::id()));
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
