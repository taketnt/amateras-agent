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
    fs::{self, OpenOptions},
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

pub(super) fn regular(path: &Path, max: u64) -> io::Result<(Vec<u8>, u64)> {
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
    let mut options = OpenOptions::new();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(target_os = "linux")]
    options.custom_flags(0o400000 | 0o4000);
    #[cfg(target_os = "macos")]
    options.custom_flags(0x100 | 0x4);
    let mut file = options.read(true).open(path)?;
    if path.canonicalize()? != path || !plain(&path.symlink_metadata()?) {
        return Err(invalid_tree());
    }
    let opened = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let current = path.symlink_metadata()?;
        if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino())
            || (current.dev(), current.ino()) != (opened.dev(), opened.ino())
            || opened.nlink() != 1
        {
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

use super::desktop_plugin_install::{checked_name, RootWriter};

fn component(name: &str) -> bool {
    checked_name(name) == Ok(name)
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn exact_dir(path: &Path) -> io::Result<()> {
    if directory(path)? != path {
        return Err(invalid_tree());
    }
    Ok(())
}

fn children(folder: &Path) -> io::Result<Vec<String>> {
    if !exists(folder)? {
        return Ok(vec![]);
    }
    exact_dir(folder)?;
    let mut out = Vec::new();
    for item in fs::read_dir(folder)? {
        let item = item?;
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if component(&name) && !item.file_type()?.is_file() {
            if out.len() >= MAX_ENTRIES {
                return Err(invalid_tree());
            }
            out.push(name);
        }
    }
    out.sort();
    Ok(out)
}

fn text_file(path: &Path) -> Option<String> {
    let (data, _) = regular(path, 256 * 1024).ok()?;
    String::from_utf8(
        data.strip_prefix(&[239, 187, 191])
            .unwrap_or(&data)
            .to_vec(),
    )
    .ok()
}

// Read the top-level scalar as spelled, including trailing zeroes in 1.10.
fn declared_version(text: &str) -> Option<String> {
    use saphyr_parser::{Event, ParseOptions, Parser};
    let mut depth = 0;
    let mut key = None;
    let mut version = None;
    let mut documents = 0;
    let options = ParseOptions::default().max_block_depth(MAX_DEPTH);
    for event in Parser::new_from_str_with_options(text, options) {
        match event.ok()?.0 {
            Event::DocumentStart(_) => {
                documents += 1;
                if documents > 1 {
                    return None;
                }
            }
            Event::SequenceStart(..) if depth == 0 => return None,
            Event::MappingStart(..) | Event::SequenceStart(..) => {
                if depth == 1 {
                    key.take()?;
                }
                depth += 1;
            }
            Event::MappingEnd | Event::SequenceEnd => depth -= 1,
            Event::Scalar(s, ..) if depth == 1 => {
                if let Some(field) = key.take() {
                    if field == "version" && !s.trim().is_empty() {
                        version = Some(s.trim().to_owned());
                    }
                } else {
                    key = Some(s.to_string());
                }
            }
            Event::Alias(_) if depth == 1 => {
                key.take()?;
            }
            _ => {}
        }
    }
    version
}

fn package_info(package: &Path, source: &Path, name: &str, mtime: u64) -> Value {
    let mut marker = json!({"package":name,"source":source,"sourceMtimeMs":mtime});
    if let Some(version) = super::plugins_manifest::MANIFEST_FILES
        .iter()
        .find_map(|file| text_file(&package.join(file)))
        .and_then(|s| declared_version(&s))
    {
        marker["version"] = json!(version);
    }
    if let Some(data) = text_file(&package.join(".hermes-catalog.json"))
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| v["repo"].as_str().is_some_and(|s| !s.is_empty()))
    {
        for (src, dst) in [
            ("repo", "repo"),
            ("sha", "sha"),
            ("catalog_name", "catalogName"),
        ] {
            if data[src].is_string() {
                marker[dst] = data[src].clone();
            }
        }
    }
    marker
}

fn marker_at(target: &Path, name: &str) -> io::Result<Option<Value>> {
    if !exists(target)? {
        return Ok(None);
    }
    exact_dir(target)?;
    let marker = target.join(PACKAGE_MARKER);
    if !exists(&marker)? {
        return Ok(None);
    }
    let (data, _) = regular(&marker, METADATA_LIMIT)?;
    let record: Value =
        serde_json::from_slice(data.strip_prefix(&[239, 187, 191]).unwrap_or(&data))?;
    if record["package"] != name
        || record["source"].as_str().is_none_or(str::is_empty)
        || exists(&target.join(INSTALL_ORIGIN))?
    {
        return Err(invalid_tree());
    }
    Ok(Some(record))
}

fn source_dir(package: &Path) -> io::Result<Option<PathBuf>> {
    if !exists(package)? {
        return Ok(None);
    }
    exact_dir(package)?;
    for folder in [package.to_owned(), package.join("desktop")] {
        if !exists(&folder)? {
            continue;
        }
        exact_dir(&folder)?;
        let entry = folder.join("plugin.js");
        if exists(&entry)? {
            let meta = entry.symlink_metadata()?;
            if !meta.is_file() || !plain(&meta) {
                return Err(invalid_tree());
            }
            return Ok(Some(folder));
        }
    }
    Ok(None)
}

fn publish_package(
    writer: &mut RootWriter,
    package: &Path,
    source: &Path,
    target: &Path,
    name: &str,
) -> io::Result<bool> {
    let mut tree = DesktopTree::read(source, source == package)?;
    if tree.nodes.contains_key(PACKAGE_MARKER) || tree.nodes.contains_key(INSTALL_ORIGIN) {
        return Err(invalid_tree());
    }
    tree.entry_digest("plugin.js")?;
    let marker = package_info(package, source, name, tree.entry_mtime);
    let expected = if exists(target)? {
        let existing = marker_at(target, name)?;
        let mut previous = DesktopTree::read(target, false)?;
        let fingerprint = previous.fingerprint();
        if let Some(old) = existing {
            previous.nodes.remove(PACKAGE_MARKER);
            if previous.nodes == tree.nodes && old == marker {
                return Ok(false);
            }
        } else if previous.nodes != tree.nodes {
            // Only adopt a pre-marker copy when the entire folder matches.
            return Ok(false);
        }
        Some(fingerprint)
    } else {
        None
    };
    tree.metadata(PACKAGE_MARKER, &marker)?;
    writer.publish_tree(target, expected.as_deref(), Some(&tree))?;
    Ok(true)
}

/// A trusted local installation and its shared Desktop destination.
/// Sources are reconstructed from known homes, never opened from marker text.
pub struct DesktopProfiles {
    home: PathBuf,
    app: PathBuf,
}

impl DesktopProfiles {
    pub fn new(home: &Path, app: &Path) -> io::Result<Self> {
        let home = directory(home)?;
        let app = directory(app)?;
        if home.starts_with(&app)
            || app.starts_with(home.join("plugins"))
            || app.starts_with(home.join("profiles"))
            || home.to_str().is_none()
            || app.to_str().is_none()
        {
            return Err(invalid_tree());
        }
        Ok(Self { home, app })
    }
    pub fn root(&self) -> &Path {
        &self.app
    }
    fn homes(&self) -> io::Result<Vec<(String, PathBuf)>> {
        exact_dir(&self.home)?;
        let mut homes = vec![("default".to_string(), self.home.clone())];
        let profiles = self.home.join("profiles");
        for profile in children(&profiles)? {
            if profile.eq_ignore_ascii_case("default") {
                continue;
            }
            let path = profiles.join(&profile);
            homes.push((profile, path));
        }
        Ok(homes)
    }
    // Recognize only the two layouts under a configured home. A removed
    // profile can still own a stale copy, but an arbitrary path cannot.
    fn marker_profile(&self, marker: &Value, name: &str) -> io::Result<String> {
        let source = Path::new(marker["source"].as_str().ok_or_else(invalid_tree)?);
        let default = self.home.join("plugins").join(name);
        if source == default || source == default.join("desktop") {
            return Ok("default".into());
        }
        let base = self.home.join("profiles");
        let profile = source
            .strip_prefix(&base)
            .ok()
            .and_then(|p| p.iter().next())
            .and_then(|v| v.to_str())
            .filter(|p| component(p) && !p.eq_ignore_ascii_case("default"))
            .ok_or_else(invalid_tree)?;
        let expected = base.join(profile).join("plugins").join(name);
        if source != expected && source != expected.join("desktop") {
            return Err(invalid_tree());
        }
        Ok(profile.to_owned())
    }

    pub fn adopt(&self, profile: &str, name: &str) -> io::Result<Value> {
        if !component(profile) || !component(name) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut writer = RootWriter::acquire(&self.app)?;
        let (_, home) = self
            .homes()?
            .into_iter()
            .find(|(p, _)| p == profile)
            .ok_or(io::ErrorKind::NotFound)?;
        exact_dir(&home)?;
        let plugins = home.join("plugins");
        exact_dir(&plugins)?;
        let package = plugins.join(name);
        let source = source_dir(&package)?.ok_or(io::ErrorKind::NotFound)?;
        let target = self.app.join(name);
        if let Some(marker) = marker_at(&target, name)? {
            self.marker_profile(&marker, name)?;
        }
        let changed = publish_package(&mut writer, &package, &source, &target, name)?;
        let published = changed.then_some(target).into_iter().collect::<Vec<_>>();
        Ok(json!({"published":published,"refused":[]}))
    }

    pub fn reconcile(&self) -> io::Result<Value> {
        let mut writer = RootWriter::acquire(&self.app)?;
        let homes = self.homes()?;
        let mut candidates: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut unavailable = BTreeSet::new();
        for (index, (_, home)) in homes.iter().enumerate() {
            match exact_dir(home).and_then(|_| children(&home.join("plugins"))) {
                Ok(names) => {
                    for name in names {
                        candidates.entry(name).or_default().push(index);
                    }
                }
                Err(_) => {
                    unavailable.insert(index);
                }
            }
        }
        for name in children(&self.app)? {
            candidates.entry(name).or_default();
        }
        let mut touched = Vec::new();
        let mut refused = Vec::new();
        for (name, mut order) in candidates {
            let target = self.app.join(&name);
            let existing = match marker_at(&target, &name) {
                Ok(marker) => marker,
                Err(_) => {
                    refused.push(json!({"name":name,"reason":"Invalid desktop destination","profile":"default"}));
                    continue;
                }
            };
            let owner = match existing
                .as_ref()
                .map(|m| self.marker_profile(m, &name))
                .transpose()
            {
                Ok(owner) => owner,
                Err(_) => {
                    refused.push(
                        json!({"name":name,"reason":"Unknown desktop source","profile":"default"}),
                    );
                    continue;
                }
            };
            let followed = owner
                .as_ref()
                .and_then(|profile| homes.iter().position(|(p, _)| p == profile));
            if let Some(index) = followed {
                order.retain(|&i| i != index);
                order.insert(0, index);
            }
            let mut accepted = false;
            let mut gone = owner.as_deref().filter(|_| followed.is_none());
            let mut failures = Vec::new();
            for index in order {
                let (profile, home) = &homes[index];
                let package = home.join("plugins").join(&name);
                let mut attempt = || -> io::Result<Option<bool>> {
                    if unavailable.contains(&index) {
                        return Err(invalid_tree());
                    }
                    let Some(source) = source_dir(&package)? else {
                        return Ok(None);
                    };
                    publish_package(&mut writer, &package, &source, &target, &name).map(Some)
                };
                match attempt() {
                    Ok(Some(changed)) => {
                        if changed {
                            touched.push(target.clone());
                        }
                        accepted = true;
                        break;
                    }
                    Ok(None) => {
                        if followed == Some(index) {
                            gone = Some(profile);
                        }
                    }
                    Err(_) => {
                        failures.push(json!({"name":name,"profile":profile,"reason":"Cannot publish desktop package"}));
                        if followed == Some(index) {
                            break;
                        }
                    }
                }
            }
            if !accepted {
                refused.extend(failures);
                if let Some(profile) = gone {
                    let result = (|| {
                        let tree = DesktopTree::read(&target, false)?;
                        if marker_at(&target, &name)? != existing {
                            return Err(invalid_tree());
                        }
                        writer.publish_tree(&target, Some(&tree.fingerprint()), None)
                    })();
                    if result.is_ok() {
                        touched.push(target);
                    } else {
                        refused.push(json!({"name":name,"profile":profile,"reason":"Cannot remove desktop copy"}));
                    }
                }
            }
        }
        Ok(json!({"touched":touched,"refused":refused}))
    }
}
