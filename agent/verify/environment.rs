use super::recipes::{detect_recipe, normalize_recipe};
use crate::{
    cron::jobs_time::{now_epoch, utc_iso},
    utils::files::{atomic_replace, fsync_directory, mkstemp_beside},
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub fn manifest_path(root: &Path) -> PathBuf {
    root.join(".amateras/environment.json")
}

pub fn load_manifest(root: &Path) -> Option<Value> {
    let path = manifest_path(root);
    if root.join(".amateras").is_symlink() || path.is_symlink() || !path.is_file() {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    normalize_recipe(value.get("recipe").unwrap_or(&value))
}

pub fn load_or_detect(root: &Path) -> Option<(Value, &'static str)> {
    load_manifest(root)
        .map(|r| (r, "manifest"))
        .or_else(|| detect_recipe(root).map(|r| (r, "detected")))
}

pub fn save_manifest(root: &Path, recipe: &Value) -> io::Result<PathBuf> {
    let dir = root.join(".amateras");
    let path = manifest_path(root);
    if dir.is_symlink() || path.is_symlink() || !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid manifest location",
        ));
    }
    let normalized = normalize_recipe(recipe).ok_or_else(|| io::Error::other("invalid recipe"))?;
    let doc = json!({"version":1,"recipe":normalized,"updatedAt":utc_iso(now_epoch())});
    fs::create_dir_all(&dir)?;
    let (mut file, tmp) = mkstemp_beside(&path, ".environment-", ".tmp")?;
    let result = (|| {
        writeln!(file, "{doc:#}")?;
        file.sync_all()?;
        drop(file);
        atomic_replace(&tmp, &path)?;
        fsync_directory(&dir);
        Ok(path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[test]
fn saved_manifest_overrides_detection() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "amateras-verify-{}-{}-{}",
        std::process::id(),
        now_epoch(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    save_manifest(&root, &json!({"name":"edited","test":["custom"]})).unwrap();
    let (recipe, source) = load_or_detect(&root).unwrap();
    assert_eq!(source, "manifest");
    assert_eq!(recipe["test"], json!(["custom"]));
    fs::write(
        manifest_path(&root),
        "\u{feff}{\"name\":\"legacy\",\"test\":[\"run\"]}",
    )
    .unwrap();
    assert_eq!(load_manifest(&root).unwrap()["name"], "legacy");
    fs::write(manifest_path(&root), "{").unwrap();
    assert_eq!(load_or_detect(&root).unwrap().1, "detected");
    fs::remove_dir_all(root).unwrap();
}
