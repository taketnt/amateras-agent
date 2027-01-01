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

pub struct CheckpointManager<'a> {
    pub base: &'a Path,
    pub git: &'a dyn super::pruning::Git,
    pub max_snapshots: usize,
}

fn parse_shortstat(stats: &str, entry: &mut Value) {
    for part in stats.split(',') {
        let mut words = part.split_whitespace();
        let Some(count) = words.next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        let key = match words.next() {
            Some("file" | "files") => "files_changed",
            Some("insertion(+)" | "insertions(+)") => "insertions",
            Some("deletion(-)" | "deletions(-)") => "deletions",
            _ => continue,
        };
        entry[key] = count.into();
    }
}

impl CheckpointManager<'_> {
    pub fn list_checkpoints(&self, working_dir: &Path) -> io::Result<Vec<Value>> {
        let store = store_path(self.base);
        if !store_has_head(&store) || self.max_snapshots == 0 {
            return Ok(vec![]);
        }
        let cwd = normalize_path(working_dir)?;
        let reference = ref_name(&project_hash(&cwd)?);
        let run = |args: &[&str]| {
            self.git
                .run(Some(&store), &cwd, args, &[], super::pruning::GIT_TIMEOUT)
        };
        let Ok(bytes) = run(&[
            "log",
            &reference,
            "--format=%H|%h|%aI|%s",
            "-n",
            &self.max_snapshots.to_string(),
        ]) else {
            return Ok(vec![]);
        };
        let mut rows = Vec::new();
        for line in String::from_utf8_lossy(&bytes)
            .lines()
            .take(self.max_snapshots)
        {
            let parts: Vec<_> = line.splitn(4, '|').collect();
            if parts.len() != 4 || validate_commit_hash(parts[0]).is_err() {
                continue;
            }
            let mut item = serde_json::json!({
                "hash":parts[0], "short_hash":parts[1], "timestamp":parts[2], "reason":parts[3],
                "files_changed":0, "insertions":0, "deletions":0,
            });
            let parent = format!("{}~1", parts[0]);
            if let Ok(stat) = run(&["diff", "--shortstat", &parent, parts[0]]) {
                parse_shortstat(&String::from_utf8_lossy(&stat), &mut item);
            }
            rows.push(item);
        }
        Ok(rows)
    }

    pub fn list_all_checkpoints(&self) -> io::Result<Vec<Value>> {
        let store = store_path(self.base);
        let mut rows = Vec::new();
        if !store_has_head(&store) {
            return Ok(rows);
        }
        for meta in list_projects(&store)? {
            let Some(dir) = meta
                .get("workdir")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
            else {
                continue;
            };
            for mut item in self.list_checkpoints(Path::new(dir))? {
                item["workdir"] = dir.into();
                rows.push(item);
            }
        }
        rows.sort_by(|a, b| b["timestamp"].as_str().cmp(&a["timestamp"].as_str()));
        Ok(rows)
    }

    pub fn get_working_dir_for_path(&self, path: &Path, home: &Path) -> io::Result<PathBuf> {
        let path = normalize_path(path)?;
        let candidate = if path.is_dir() {
            path.as_path()
        } else {
            path.parent().ok_or(io::ErrorKind::InvalidInput)?
        };
        let projects = list_projects(&store_path(self.base))?;
        let owner = projects
            .iter()
            .filter_map(|m| m.get("workdir")?.as_str().map(Path::new))
            .filter(|d| d.is_absolute() && candidate.starts_with(d))
            .max_by_key(|d| d.components().count());
        if let Some(dir) = owner {
            return Ok(dir.to_owned());
        }
        let markers = [
            ".git",
            "pyproject.toml",
            "package.json",
            "Cargo.toml",
            "go.mod",
            "Makefile",
            "pom.xml",
            ".hg",
            "Gemfile",
        ];
        let home = normalize_path(home)?;
        for dir in candidate.ancestors() {
            if home.starts_with(dir) || dir.parent().is_none() {
                break;
            }
            if markers.iter().any(|m| dir.join(m).exists()) {
                return Ok(dir.to_owned());
            }
        }
        Ok(candidate.to_owned())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_CHECKPOINT_TIMEOUT",
        InputType::Integer,
        Some("30"),
    )]
};

crate::native::patterns::compiled!(COMMIT_HASH_PATTERN, r#"^[0-9a-fA-F]{4,64}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        sha256,
    }
    Result {
        diff,
        stat,
        success,
    }
}

pub const LEDGER_MAX_ENTRIES: usize = 2000;
pub const MAX_FILES: usize = 50_000;

crate::native::inputs::required! {
    Cp {
        reason,
        short_hash,
        timestamp,
    }
    Meta {
        last_touch,
        workdir,
    }
    Plan {
        restore,
        skipped,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Meta {
        workdir ["workdir"],
    }
    Ts {
        t ["T"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cp {
        files_changed => 0,
        insertions => 0,
        workdir => "",
    }
    Plan {
        error => "Safe-restore plan failed",
        ledger_empty,
        success,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_deletions ["deletions"],
        set_files_changed ["files_changed"],
        set_insertions ["insertions"],
        set_workdir ["workdir"],
    }
    InitEnv {
        set_git_config_global ["GIT_CONFIG_GLOBAL"],
        set_git_config_nosystem ["GIT_CONFIG_NOSYSTEM"] => "1",
        set_git_config_system ["GIT_CONFIG_SYSTEM"],
    }
    Meta {
        set_created_at ["created_at"],
        set_hash ["_hash"],
        set_last_touch ["last_touch"],
        set_workdir ["workdir"],
    }
    Result {
        set_empty ["empty"] => true,
        set_failed_deletes ["failed_deletes"],
        set_file ["file"],
        set_restored_files ["restored_files"],
        set_skipped_oversize ["skipped_oversize"],
        set_skipped_user_edits ["skipped_user_edits"],
    }
}

crate::native::inputs::checks! {
    Plan {
        has_ledger_empty ["ledger_empty"] truthy,
        has_success ["success"] truthy,
    }
    Result {
        has_diff ["diff"] truthy,
        has_stat ["stat"] truthy,
        has_success ["success"] truthy,
    }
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

    #[test]
    fn list_history_preserves_reason_and_handles_initial_commit() {
        struct Fixture;
        impl super::super::pruning::Git for Fixture {
            fn run(
                &self,
                _store: Option<&Path>,
                _cwd: &Path,
                args: &[&str],
                _env: &[(&str, &str)],
                _timeout: u64,
            ) -> io::Result<Vec<u8>> {
                match args[0] {
                    "log" => Ok(
                        b"aabbccdd|aabb|2025-03-05|first | note\n11223344|1122|2025-03-03|initial"
                            .to_vec(),
                    ),
                    "diff" if args[3] == "aabbccdd" => {
                        Ok(b" 2 files changed, 3 insertions(+), 1 deletion(-)".to_vec())
                    }
                    _ => Err(io::ErrorKind::NotFound.into()),
                }
            }
        }
        let tmp = std::env::temp_dir().join(format!("aa-history-{}", std::process::id()));
        let root = tmp.join("project");
        let base = tmp.join("checkpoints");
        let store = store_path(&base);
        fs::create_dir(&tmp).unwrap();
        fs::create_dir_all(store.join("projects")).unwrap();
        fs::create_dir_all(root.join("nested")).unwrap();
        // Registered work directories are stored with links resolved.
        let root = fs::canonicalize(root).unwrap();
        fs::write(store.join("HEAD"), "").unwrap();
        fs::write(
            store.join("projects/id.json"),
            serde_json::json!({"workdir":root}).to_string(),
        )
        .unwrap();
        let manager = CheckpointManager {
            base: &base,
            git: &Fixture,
            max_snapshots: 5,
        };
        let rows = manager.list_all_checkpoints().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["reason"], "first | note");
        assert_eq!(rows[0]["files_changed"], 2);
        assert_eq!(rows[0]["insertions"], 3);
        assert_eq!(rows[0]["deletions"], 1);
        assert_eq!(rows[1]["files_changed"], 0);
        assert_eq!(
            manager
                .get_working_dir_for_path(&root.join("nested/item"), &tmp)
                .unwrap(),
            root
        );
        fs::remove_dir_all(tmp).unwrap();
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
