//! Component-based containment for both lexical and resolved paths.
use std::{
    env, fs, io,
    path::{Component, Path, PathBuf},
};
fn normalize(p: &Path, resolve: bool) -> io::Result<PathBuf> {
    let mut out = if resolve {
        env::current_dir()?
    } else {
        PathBuf::new()
    };
    for part in p.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if out.file_name().is_some() {
                    out.pop();
                } else if !out.has_root() {
                    out.push(part)
                }
            }
            Component::Normal(name) => {
                out.push(name);
                if resolve {
                    match fs::canonicalize(&out) {
                        Ok(path) => out = path,
                        Err(e)
                            if e.kind() == io::ErrorKind::NotFound
                                && fs::symlink_metadata(&out)
                                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            other => out.push(other),
        }
    }
    Ok(out)
}
pub fn is_within(path: &Path, root: &Path, resolve: bool) -> bool {
    if path.as_os_str().is_empty() || root.as_os_str().is_empty() {
        return false;
    }
    let (Ok(target), Ok(base)) = (normalize(path, resolve), normalize(root, resolve)) else {
        return false;
    };
    // Normalizing "." yields an empty PathBuf, which also prefixes absolute paths.
    if target.has_root() != base.has_root() {
        return false;
    }
    target
        .strip_prefix(base)
        .is_ok_and(|tail| !tail.components().any(|p| p == Component::ParentDir))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn containment_is_not_a_string_prefix() {
        for (p, r, yes) in [
            ("foo", "foo", true),
            ("foo/../foo/a", "foo", true),
            ("foo2/a", "foo", false),
            ("../x", ".", false),
            ("a/../b", "a", false),
            ("", "", false),
            ("../a/x", "../a", true),
        ] {
            assert_eq!(is_within(Path::new(p), Path::new(r), false), yes)
        }
    }
    #[cfg(unix)]
    #[test]
    fn resolve_existing_symlinks_before_missing_leaves() {
        let dir = env::temp_dir().join(format!("amateras-contain-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        std::os::unix::fs::symlink("..", dir.join("alias")).unwrap();
        assert!(!is_within(&dir.join("alias/missing"), &dir, true));
        assert!(is_within(&dir.join("alias/missing"), &dir, false));
        assert!(is_within(&dir.join("missing/nested"), &dir, true));
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod tool_path_tests {
    use super::*;
    #[test]
    fn lexical_anchors() {
        for (path, root, expected) in [
            ("/a", ".", false),
            ("/", "a/..", false),
            ("a", ".", true),
            ("../b", "..", true),
            ("../../b", "..", false),
            ("a/../../b", ".", false),
        ] {
            assert_eq!(
                is_within(Path::new(path), Path::new(root), false),
                expected,
                "{path} {root}"
            );
        }
    }
}
