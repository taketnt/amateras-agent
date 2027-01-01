//! Publish checkout metadata independently of any remote update operation.
use crate::utils::files::{atomic_write, WriteOptions};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub const BOOTSTRAP_RECEIPT: &str = ".amateras-bootstrap-complete";

fn save(path: &Path, prefix: &str, doc: &Value) -> io::Result<()> {
    let opts = WriteOptions {
        tmp_prefix: prefix,
        fsync_dir: true,
        mode: Some(0o600),
        ..Default::default()
    };
    atomic_write(path, &opts, |file| {
        serde_json::to_writer_pretty(&mut *file, doc)?;
        writeln!(file)
    })
}

pub fn refresh_bootstrap_receipt(root: &Path, stamp: &Value, completed_at: &str) -> io::Result<()> {
    let path = root.join(BOOTSTRAP_RECEIPT);
    let mut receipt = match fs::read_to_string(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(text) => serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({})),
        Err(_) => json!({}),
    };
    receipt["schemaVersion"] = json!(1);
    receipt["pinnedCommit"] = stamp["commit"].clone();
    if stamp["branch"].as_str().is_some_and(|s| !s.is_empty()) {
        receipt["pinnedBranch"] = stamp["branch"].clone();
    } else if receipt.get("pinnedBranch").is_none() {
        receipt["pinnedBranch"] = Value::Null;
    }
    receipt["completedAt"] = json!(completed_at);
    save(&path, ".amateras-bootstrap-complete.", &receipt)
}

pub trait Checkout {
    /// Inspect this exact root locally, including untracked files.
    fn git_version_info(&self, root: &Path) -> io::Result<Value>;
    fn reset_version_cache(&self);
    fn utc_iso(&self) -> String;
    fn utc_millis_z(&self) -> String;
}

pub fn write_source_stamp(
    root: &Path,
    adopted: bool,
    checkout: &impl Checkout,
) -> io::Result<Option<Value>> {
    let root = root.canonicalize()?;
    let path = root.join("install-stamp.json");
    let info = checkout.git_version_info(&root)?;
    let Some(commit) = info["commit"].as_str().filter(|s| !s.is_empty()) else {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => (),
        }
        checkout.reset_version_cache();
        return Ok(None);
    };
    let built_at = checkout.utc_iso();
    let mut stamp = json!({
        "schemaVersion": 2, "commit": commit, "commitDate": info["commit_date"],
        "branch": info["branch"], "builtAt": built_at, "dirty": info["dirty"],
        "source": "git", "distribution": null, "updateMechanism": "self",
        "baseVersion": info["base_version"], "displayVersion": info["derived_version"],
        "distance": info["distance"], "payload": "bootstrap", "tag": null,
    });
    if adopted {
        stamp["adoptedAt"] = json!(built_at);
    }
    save(&path, ".install-stamp.", &stamp)?;
    checkout.reset_version_cache();
    refresh_bootstrap_receipt(&root, &stamp, &checkout.utc_millis_z())?;
    Ok(Some(stamp))
}

crate::native::inputs::required! {
    Stamp {
        built_at ["builtAt"],
    }
}

crate::native::inputs::assign! {
    Stamp {
        set_adopted_at ["adoptedAt"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Local(Value);

    impl Checkout for Local {
        fn git_version_info(&self, root: &Path) -> io::Result<Value> {
            assert!(root.is_absolute());
            Ok(self.0.clone())
        }
        fn reset_version_cache(&self) {}
        fn utc_iso(&self) -> String {
            "2026-01-01T00:00:00+00:00".into()
        }
        fn utc_millis_z(&self) -> String {
            "2026-01-01T00:00:00.000Z".into()
        }
    }

    #[test]
    fn adoption_does_not_create_receipt_or_forget_detached_branch() {
        let root = std::env::temp_dir().join(format!("amateras-stamp-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let receipt = root.join(BOOTSTRAP_RECEIPT);
        let git = Local(json!({"commit":"abc","branch":null}));
        let stamp = write_source_stamp(&root, true, &git).unwrap().unwrap();
        assert_eq!(stamp["adoptedAt"], stamp["builtAt"]);
        assert!(!receipt.exists());
        fs::write(&receipt, "\u{feff}{\"pinnedBranch\":\"stable\"}").unwrap();
        write_source_stamp(&root, false, &git).unwrap();
        let data: Value = serde_json::from_slice(&fs::read(receipt).unwrap()).unwrap();
        assert_eq!(data["pinnedBranch"], "stable");
        assert_eq!(data["pinnedCommit"], "abc");
        assert!(write_source_stamp(&root, false, &Local(Value::Null))
            .unwrap()
            .is_none());
        assert!(!root.join("install-stamp.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
