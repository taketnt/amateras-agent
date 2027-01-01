//! Metadata for a regular desktop tree checked by the local staging host.
use serde_json::Value;
use std::collections::BTreeSet;

pub const TREE_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub const ROOT_LAYOUT_SKIP: [&str; 2] = [".git", "__pycache__"];

pub fn desktop_source(files: &BTreeSet<String>) -> Option<&'static str> {
    if files.contains("plugin.js") {
        Some("")
    } else if files.contains("desktop/plugin.js") {
        Some("desktop")
    } else {
        None
    }
}

pub fn digest<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record[key]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Only a complete, link-free inventory can be published. The publisher must
/// recheck the tree and size under the root writer lock before swapping it.
pub fn check_desktop_tree(
    files: &BTreeSet<String>,
    staged: &Value,
) -> Result<&'static str, &'static str> {
    let base = desktop_source(files).ok_or("missing_desktop")?;
    if staged["desktop_regular"] != true
        || staged["desktop_bytes"]
            .as_u64()
            .is_none_or(|n| n > TREE_MAX_BYTES)
        || digest(staged, "desktop_digest").is_none()
    {
        return Err("invalid_desktop_tree");
    }
    for file in files {
        let relative = if base.is_empty() {
            file.as_str()
        } else if let Some(name) = file.strip_prefix("desktop/") {
            name
        } else {
            continue;
        };
        if relative.split('/').any(|part| {
            matches!(part, "" | "." | "..")
                || part.contains(['\\', ':'])
                || part.chars().any(char::is_control)
        }) || matches!(relative, ".hermes-package.json" | ".hermes-origin.json")
        {
            return Err("invalid_desktop_tree");
        }
    }
    Ok(base)
}

use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const PACKAGE_MARKER: &str = ".hermes-package.json";
pub const INSTALL_ORIGIN: &str = ".hermes-origin.json";
const MAX_ENTRIES: usize = 16_384;
const MAX_DEPTH: usize = 64;
const METADATA_LIMIT: u64 = 16 * 1024;

pub(super) fn invalid_tree() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid desktop plugin tree")
}

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}
pub(super) fn directory(path: &Path) -> io::Result<PathBuf> {
    let meta = path.symlink_metadata()?;
    if !path.is_absolute() || !plain(&meta) || !meta.is_dir() {
        return Err(invalid_tree());
    }
    path.canonicalize()
}

fn regular(path: &Path, max: u64) -> io::Result<(Vec<u8>, u64)> {
    let meta = path.symlink_metadata()?;
    if !plain(&meta) || !meta.is_file() || meta.len() > max {
        return Err(invalid_tree());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(invalid_tree());
        }
    }
    let mut file = File::open(path)?;
    let opened = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
            return Err(invalid_tree());
        }
    }
    if !opened.is_file() || opened.len() != meta.len() {
        return Err(invalid_tree());
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(max + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() || file.metadata()?.modified()? != meta.modified()? {
        return Err(invalid_tree());
    }
    let modified = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    Ok((bytes, modified))
}

/// Materialize bounded regular files before publication. The writer copies
/// these exact bytes, never a second directory traversal after validation.
#[derive(Default)]
pub(super) struct DesktopTree {
    nodes: BTreeMap<String, Option<Vec<u8>>>,
    total: u64,
    entry_mtime: u64,
}
impl DesktopTree {
    pub(super) fn read(root: &Path, source: bool) -> io::Result<Self> {
        if directory(root)? != root {
            return Err(invalid_tree());
        }
        let mut tree = Self::default();
        tree.visit(root, "", 0, source)?;
        Ok(tree)
    }
    fn visit(&mut self, folder: &Path, prefix: &str, depth: usize, source: bool) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(invalid_tree());
        }
        let mut names = BTreeSet::new();
        for child in fs::read_dir(folder)? {
            let child = child?;
            let name = child
                .file_name()
                .into_string()
                .map_err(|_| invalid_tree())?;
            if source && depth == 0 && ROOT_LAYOUT_SKIP.contains(&name.as_str()) {
                continue;
            }
            if self.nodes.len() >= MAX_ENTRIES
                || name.contains(['\\', ':'])
                || name.chars().any(char::is_control)
                || !names.insert(name.to_lowercase())
                || name.ends_with(['.', ' '])
            {
                return Err(invalid_tree());
            }
            let key = format!("{prefix}{name}");
            let relative = key.strip_prefix("desktop/").unwrap_or(&key);
            let marker = [PACKAGE_MARKER, INSTALL_ORIGIN]
                .iter()
                .any(|n| n.eq_ignore_ascii_case(relative));
            if marker
                && (source
                    || depth != 0
                    || ![PACKAGE_MARKER, INSTALL_ORIGIN].contains(&name.as_str()))
            {
                return Err(invalid_tree());
            }
            let path = child.path();
            let meta = path.symlink_metadata()?;
            if !plain(&meta) {
                return Err(invalid_tree());
            }
            if meta.is_dir() {
                if marker || directory(&path)? != path {
                    return Err(invalid_tree());
                }
                self.nodes.insert(key.clone(), None);
                self.visit(&path, &format!("{key}/"), depth + 1, source)?;
            } else {
                let max = if marker {
                    METADATA_LIMIT
                } else {
                    TREE_MAX_BYTES - self.total
                };
                let (data, modified) = regular(&path, max)?;
                if !marker {
                    self.total += data.len() as u64
                }
                if key == "plugin.js"
                    || (key == "desktop/plugin.js" && !self.nodes.contains_key("plugin.js"))
                {
                    self.entry_mtime = modified;
                }
                self.nodes.insert(key, Some(data));
            }
        }
        Ok(())
    }
    pub(super) fn fingerprint(&self) -> String {
        let mut hash = Sha256::new();
        for (path, contents) in &self.nodes {
            hash.update((path.len() as u64).to_le_bytes());
            hash.update(path.as_bytes());
            hash.update([u8::from(contents.is_some())]);
            if let Some(bytes) = contents {
                hash.update((bytes.len() as u64).to_le_bytes());
                hash.update(bytes)
            }
        }
        format!("{:x}", hash.finalize())
    }
    fn files(&self) -> BTreeSet<String> {
        self.nodes
            .iter()
            .filter(|(_, v)| v.is_some())
            .map(|(k, _)| k.clone())
            .collect()
    }
    fn entry_digest(&self, key: &str) -> io::Result<String> {
        let bytes = self
            .nodes
            .get(key)
            .and_then(Option::as_ref)
            .ok_or_else(invalid_tree)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
    pub(super) fn staged(&self, metadata: &Value) -> io::Result<Value> {
        let files = self.files();
        let layout = desktop_source(&files).ok_or_else(invalid_tree)?;
        let entry = if layout.is_empty() {
            "plugin.js"
        } else {
            "desktop/plugin.js"
        };
        let mut record = metadata.clone();
        if !record.is_object() {
            return Err(invalid_tree());
        }
        record["files"] = json!(files);
        record["digest"] = json!(self.fingerprint());
        record["desktop_digest"] = json!(self.entry_digest(entry)?);
        record["desktop_regular"] = json!(true);
        record["desktop_bytes"] = json!(self.total);
        Ok(record)
    }
    pub(super) fn installed(&self) -> io::Result<Value> {
        let mut record = json!({"regular":true,"owned":true,"digest":self.fingerprint(),
            "desktop_digest":self.entry_digest("plugin.js")?});
        if let Some(Some(data)) = self.nodes.get(PACKAGE_MARKER) {
            let marker: Value =
                serde_json::from_slice(data.strip_prefix(&[239, 187, 191]).unwrap_or(data))?;
            let name = marker["package"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(invalid_tree)?;
            if marker["source"].as_str().is_none_or(str::is_empty)
                || self.nodes.contains_key(INSTALL_ORIGIN)
            {
                return Err(invalid_tree());
            }
            record["package"] = json!(name);
        }
        Ok(record)
    }
    pub(super) fn prepare(mut self, plan: &Value, repo: &str) -> io::Result<Self> {
        if plan["layout"] == "desktop" {
            self.nodes = self
                .nodes
                .into_iter()
                .filter_map(|(key, data)| key.strip_prefix("desktop/").map(|s| (s.into(), data)))
                .collect();
        }
        if plan["desktop_digest"] != self.entry_digest("plugin.js")? {
            return Err(invalid_tree());
        }
        if plan["package"].is_string() {
            self.metadata(
                PACKAGE_MARKER,
                &json!({"package":plan["package"],"source":plan["path"],
                "repo":repo,"sourceMtimeMs":self.entry_mtime}),
            )?;
        } else if plan["catalog_name"].is_string() {
            self.metadata(
                INSTALL_ORIGIN,
                &json!({"catalogName":plan["catalog_name"],"repo":repo,"sha":plan["revision"]}),
            )?;
        }
        Ok(self)
    }
    fn metadata(&mut self, name: &str, doc: &Value) -> io::Result<()> {
        let mut bytes = serde_json::to_vec_pretty(doc)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > METADATA_LIMIT {
            return Err(invalid_tree());
        }
        self.nodes.insert(name.into(), Some(bytes));
        Ok(())
    }
    pub(super) fn write(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir(folder)?;
        for (key, node) in &self.nodes {
            let path = folder.join(key);
            if let Some(data) = node {
                let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
                file.write_all(data)?;
                file.sync_all()?;
            } else {
                fs::create_dir(path)?
            }
        }
        if Self::read(folder, false)?.fingerprint() != self.fingerprint() {
            return Err(invalid_tree());
        }
        Ok(())
    }
}
