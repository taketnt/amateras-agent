use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

pub fn validate_commit_hash(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err("Empty commit hash".into());
    }
    if value.starts_with('-') {
        return Err(format!(
            "Invalid commit hash (must not start with '-'): {value:?}"
        ));
    }
    if !(4..=64).contains(&value.len()) || !value.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!(
            "Invalid commit hash (expected 4-64 hex characters): {value:?}"
        ));
    }
    Ok(())
}

pub fn normalize_path(path: &Path) -> io::Result<PathBuf> {
    let path = if let Ok(rest) = path.strip_prefix("~") {
        PathBuf::from(std::env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?).join(rest)
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut resolved = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                resolved.push(name);
                match resolved.symlink_metadata() {
                    Ok(meta) if meta.is_symlink() => resolved = resolved.canonicalize()?,
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
            _ => resolved.push(part.as_os_str()),
        }
    }
    Ok(resolved)
}

pub fn validate_file_path(file: &str, working_dir: &Path) -> Result<(), String> {
    if file.trim().is_empty() || file.contains('\0') {
        return Err("Empty or invalid file path".into());
    }
    if Path::new(file).is_absolute() {
        return Err(format!(
            "File path must be relative, got absolute path: {file:?}"
        ));
    }
    let root = normalize_path(working_dir).map_err(|e| e.to_string())?;
    let target = normalize_path(&root.join(file)).map_err(|e| e.to_string())?;
    if !target.starts_with(&root) {
        return Err(format!(
            "File path escapes the working directory via traversal: {file:?}"
        ));
    }
    Ok(())
}

pub fn project_hash(working_dir: &Path) -> io::Result<String> {
    let path = normalize_path(working_dir)?;
    let bytes = path.to_str().ok_or(io::ErrorKind::InvalidData)?.as_bytes();
    Ok(format!("{:x}", Sha256::digest(bytes))[..16].to_owned())
}

pub fn store_path(base: &Path) -> PathBuf {
    base.join("store")
}
pub fn store_has_head(store: &Path) -> bool {
    store.join("HEAD").is_file()
}
pub fn ref_name(hash: &str) -> String {
    format!("{}/{hash}", super::pruning::REFS_PREFIX)
}
pub fn store_pathspecs(base: &Path, working_dir: &Path) -> Vec<String> {
    let (Ok(base), Ok(root)) = (normalize_path(base), normalize_path(working_dir)) else {
        return vec![];
    };
    let Ok(rel) = base.strip_prefix(root) else {
        return vec![];
    };
    let Some(name) = rel.file_name() else {
        return vec![];
    };
    let lock = rel.with_file_name(format!(".{}.lock", name.to_string_lossy()));
    [rel, lock.as_path()]
        .iter()
        .map(|p| p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"))
        .collect()
}

pub fn stage_all_args(base: &Path, working_dir: &Path) -> Vec<String> {
    let mut args = vec!["add".into(), "-A".into()];
    let specs = store_pathspecs(base, working_dir);
    if !specs.is_empty() {
        args.push("--".into());
        args.extend(specs.into_iter().map(|s| format!(":(exclude){s}")));
    }
    args
}

pub fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let count = file.read(&mut buf)?;
        if count == 0 {
            break;
        }
        hash.update(&buf[..count]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn gitlink_paths(tree: &str) -> Vec<&str> {
    tree.split('\0')
        .filter(|s| s.starts_with("160000 commit "))
        .filter_map(|s| s.split_once('\t').map(|(_, p)| p))
        .collect()
}

pub fn list_projects(store: &Path) -> io::Result<Vec<Map<String, Value>>> {
    let entries = match fs::read_dir(store.join("projects")) {
        Ok(rows) => rows,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut result = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || path.extension().and_then(|s| s.to_str()) != Some("json")
        {
            continue;
        }
        let Some(key) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(Value::Object(mut item)) = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        else {
            continue;
        };
        item.insert("_hash".into(), key.into());
        result.push(item);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_git_inputs_and_excludes_store() {
        assert!(validate_commit_hash("Aab1").is_ok());
        for id in ["", "abcd\n", "abc", "-abc", "0x98"] {
            assert!(validate_commit_hash(id).is_err());
        }
        let root = std::env::current_dir().unwrap();
        assert!(validate_file_path("../outside", &root).is_err());
        assert!(validate_file_path("sub/../inside", &root).is_ok());
        assert_eq!(
            stage_all_args(&root.join("x/checkpoints"), &root),
            [
                "add",
                "-A",
                "--",
                ":(exclude)x/checkpoints",
                ":(exclude)x/.checkpoints.lock"
            ]
        );
        assert_eq!(
            project_hash(&root).unwrap(),
            project_hash(&root.join("sub/..")).unwrap()
        );
        assert_eq!(
            gitlink_paths("100644 blob a\tfile\x00160000 commit b\tlib dir\0"),
            ["lib dir"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escape_and_dangling_links() {
        let root = std::env::temp_dir().join(format!("amateras-paths-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink("..", root.join("outside")).unwrap();
        std::os::unix::fs::symlink("missing", root.join("broken")).unwrap();
        assert!(validate_file_path("outside/file", &root).is_err());
        assert!(validate_file_path("broken/file", &root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
