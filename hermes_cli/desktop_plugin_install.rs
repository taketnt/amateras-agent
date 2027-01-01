//! Desktop publication plans. Only the host can supply an inventory or
//! atomically replace a folder under its authorized desktop root.
use super::{
    desktop_plugin_halves::{check_desktop_tree, digest, ROOT_LAYOUT_SKIP},
    plugins_cmd_inspect::{text_param, ReviewedSource},
    plugins_cmd_install::snapshot_generation,
};
use serde_json::{json, Value};
use std::path::{Component, Path};

pub fn checked_name(raw: &str) -> Result<&str, &'static str> {
    let name = raw.trim();
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|v| {
            v.chars().count() == 1
                && v.chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        })
    });
    if name.is_empty()
        || device
        || name.starts_with('.')
        || name.ends_with('.')
        || name.chars().count() > 128
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        Err("invalid_desktop_name")
    } else {
        Ok(name)
    }
}

fn target(snapshot: &Value, folder: &str) -> Result<Value, &'static str> {
    let generation = snapshot_generation(snapshot)?;
    let root = Path::new(
        snapshot["desktop_root"]
            .as_str()
            .ok_or("missing_desktop_root")?,
    );
    if !root.is_absolute()
        || root.components().any(|p| p == Component::ParentDir)
        || root.file_name().is_none()
    {
        return Err("invalid_desktop_root");
    }
    let installed = snapshot["desktop_installed"]
        .as_object()
        .ok_or("missing_desktop_inventory")?;
    if installed
        .keys()
        .any(|k| k != folder && k.eq_ignore_ascii_case(folder))
    {
        return Err("exists");
    }
    let old = installed.get(folder);
    if old.is_some_and(|v| {
        v["regular"] != true || v["owned"] != true || digest(v, "digest").is_none()
    }) {
        return Err("unowned_desktop");
    }
    Ok(
        json!({"generation":generation,"name":folder,"path":root.join(folder),
        "expected_digest":old.map(|v|&v["digest"])}),
    )
}

pub fn desktop_install_plan(
    source: &ReviewedSource<'_>,
    params: &Value,
) -> Result<Value, &'static str> {
    let staged = source.staged;
    if text_param(params, "ref")?.is_empty()
        || !source.report["sha"].as_str().is_some_and(|s| {
            params["ref"]
                .as_str()
                .is_some_and(|r| r.trim().eq_ignore_ascii_case(s))
        })
    {
        return Err("source_moved");
    }
    if staged["scan"] != "clean" || staged["compatible"] != true {
        return Err("desktop_not_approved");
    }
    let layout = check_desktop_tree(&source.files, staged)?;
    let paired = source.report["agent"] == true;
    let name = if paired {
        source.name
    } else {
        source.report["desktop_name"]
            .as_str()
            .ok_or("missing_desktop")?
    };
    let folder = checked_name(name)?;
    let mut plan = target(source.snapshot, folder)?;
    let old = &source.snapshot["desktop_installed"][folder];
    let force = params["force"] == true;
    let adopt = source.catalog
        && !paired
        && !force
        && old.is_object()
        && old["package"].is_null()
        && digest(staged, "desktop_digest").is_some_and(|sha| old["desktop_digest"] == sha);
    if !old.is_null() && !force && !adopt {
        return Err("exists");
    }
    plan["action"] = json!("install_desktop");
    plan["adopt_only"] = json!(adopt);
    plan["force"] = json!(force);
    plan["source_name"] = json!(source.name);
    plan["source"] = json!(super::plugins_cmd_git::canonical_source(
        staged["repo"].as_str().unwrap_or_default(),
        staged["subdir"].as_str()
    )?);
    plan["revision"] = source.report["sha"].clone();
    plan["digest"] = staged["digest"].clone();
    plan["desktop_digest"] = staged["desktop_digest"].clone();
    plan["layout"] = json!(layout);
    plan["skip"] = if layout.is_empty() {
        json!(ROOT_LAYOUT_SKIP)
    } else {
        json!([])
    };
    plan["package"] = json!(paired.then_some(source.name));
    plan["catalog_name"] = json!((!paired && source.catalog).then_some(source.name));
    Ok(plan)
}

pub fn desktop_removal_plan(
    snapshot: &Value,
    name: &str,
    force: bool,
) -> Result<Value, &'static str> {
    let name = checked_name(name)?;
    let mut plan = target(snapshot, name)?;
    let old = &snapshot["desktop_installed"][name];
    if !old.is_object() {
        return Err("missing_desktop");
    }
    if !old["package"].is_null() {
        let package = checked_name(old["package"].as_str().ok_or("invalid_package")?)?;
        if !force {
            return Err("paired_desktop");
        }
        plan["unpaired_from"] = json!(package);
    }
    plan["force"] = json!(force);
    plan["action"] = json!("remove_desktop");
    Ok(plan)
}

use super::{
    desktop_plugin_halves::{directory, invalid_tree, DesktopTree, INSTALL_ORIGIN},
    plugins_admission::{AdmissionRefused, Publisher},
    plugins_cmd_inspect::review_source,
    plugins_cmd_install::PluginHost,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::PathBuf,
};

/// The host verifies this fingerprint against its local artifact before
/// registering the artifact with a publisher. No manifest is executed.
pub fn desktop_artifact(path: &Path) -> io::Result<Value> {
    DesktopTree::read(&directory(path)?, true)?.staged(&json!({}))
}

/// A desktop-only backend for one serialized profile lease. The caller
/// supplies trusted roots, ownership, reviewed pins and the approval policy.
/// Nothing here grants access to the agent installation or configuration.
pub struct DesktopPublisher<'a> {
    root: PathBuf,
    owned: BTreeSet<String>,
    sources: BTreeMap<String, (PathBuf, Value)>,
    generation: u64,
    catalog: &'a [Value],
    removed: &'a [Value],
    platform: &'a str,
    approve: &'a mut dyn FnMut(&Value) -> bool,
    approved: Option<Value>,
}

impl<'a> DesktopPublisher<'a> {
    pub fn new(
        root: &Path,
        owned: BTreeSet<String>,
        catalog: &'a [Value],
        removed: &'a [Value],
        platform: &'a str,
        approve: &'a mut dyn FnMut(&Value) -> bool,
    ) -> io::Result<Self> {
        let root = directory(root)?;
        if root.file_name().is_none()
            || root.to_str().is_none()
            || owned
                .iter()
                .any(|name| checked_name(name) != Ok(name.as_str()))
        {
            return Err(invalid_tree());
        }
        Ok(Self {
            root,
            owned,
            sources: BTreeMap::new(),
            generation: 1,
            catalog,
            removed,
            platform,
            approve,
            approved: None,
        })
    }
    /// Metadata belongs to the host's verified checkout, not to the client.
    pub fn register(&mut self, name: &str, path: &Path, record: &Value) -> io::Result<()> {
        let path = directory(path)?;
        if !super::plugin_catalog::adopted(name)
            || self.root.starts_with(&path)
            || path.starts_with(&self.root)
            || record["verified"] != true
            || record["local"] != true
            || record["revoked"] != false
        {
            return Err(invalid_tree());
        }
        let actual = DesktopTree::read(&path, true)?.staged(record)?;
        if actual["digest"] != record["digest"] {
            return Err(invalid_tree());
        }
        self.generation = self.generation.checked_add(1).ok_or_else(invalid_tree)?;
        self.approved = None;
        self.sources.insert(name.into(), (path, actual));
        Ok(())
    }
    fn inventory(&self) -> io::Result<Value> {
        if directory(&self.root)? != self.root {
            return Err(invalid_tree());
        }
        let mut snapshot = json!({"generation":self.generation,"installed":{},"staged":{},
            "desktop_root":self.root,"desktop_installed":{}});
        for (name, (_, metadata)) in &self.sources {
            snapshot["staged"][name] = metadata.clone();
        }
        for child in fs::read_dir(&self.root)? {
            let child = child?;
            let name = child
                .file_name()
                .into_string()
                .map_err(|_| invalid_tree())?;
            if name.starts_with('.') {
                continue;
            }
            // Unknown folders reserve their names, but are never opened or adopted.
            let record = if self.owned.contains(&name) {
                DesktopTree::read(&child.path(), false)
                    .and_then(|t| t.installed())
                    .ok()
            } else {
                None
            };
            snapshot["desktop_installed"][&name] = record.unwrap_or_else(|| json!({"owned":false}));
        }
        Ok(snapshot)
    }
    fn resolve_plan(&self, plan: &Value) -> io::Result<Value> {
        let snapshot = self.inventory()?;
        let force = plan["force"] == true;
        let expected = match plan["action"].as_str() {
            Some("remove_desktop") => desktop_removal_plan(
                &snapshot,
                plan["name"].as_str().ok_or_else(invalid_tree)?,
                force,
            ),
            Some("install_desktop") => {
                let name = plan["source_name"].as_str().ok_or_else(invalid_tree)?;
                let (_, record) = self.sources.get(name).ok_or_else(invalid_tree)?;
                let mut request = json!({"ref":plan["revision"],"force":force});
                if record["class"] == "catalog" {
                    request["catalog_name"] = json!(name)
                } else {
                    request["repo"] = plan["source"].clone()
                }
                let source = review_source(
                    &snapshot,
                    &request,
                    self.catalog,
                    self.removed,
                    self.platform,
                )
                .map_err(|_| invalid_tree())?;
                desktop_install_plan(&source, &request)
            }
            _ => return Err(invalid_tree()),
        }
        .map_err(|_| invalid_tree())?;
        if expected != *plan {
            return Err(invalid_tree());
        }
        Ok(expected)
    }

    fn commit(&mut self, plan: &Value) -> io::Result<()> {
        let next = self.generation.checked_add(1).ok_or_else(invalid_tree)?;
        let mut writer = RootWriter::acquire(&self.root)?;
        let checked = self.resolve_plan(plan)?;
        let name = checked["name"].as_str().ok_or_else(invalid_tree)?;
        let target = self.root.join(name);
        let install = checked["action"] == "install_desktop";
        let prepared = writer.path.join("incoming");
        if install {
            let id = checked["source_name"].as_str().ok_or_else(invalid_tree)?;
            let (path, record) = self.sources.get(id).ok_or_else(invalid_tree)?;
            let tree = DesktopTree::read(path, true)?;
            if record["digest"] != tree.fingerprint() {
                return Err(invalid_tree());
            }
            tree.prepare(&checked, record["repo"].as_str().ok_or_else(invalid_tree)?)?
                .write(&prepared)?;
        }
        // Re-read the destination after copying. Never turn a newly created
        // folder into a force replacement, or delete a changed installation.
        self.resolve_plan(&checked)?;
        if checked["adopt_only"] == true {
            fs::rename(prepared.join(INSTALL_ORIGIN), target.join(INSTALL_ORIGIN))?;
        } else {
            writer.replace(
                &target,
                checked["expected_digest"].as_str(),
                install.then_some(prepared.as_path()),
            )?;
        }
        if install {
            self.owned.insert(name.into());
        } else {
            self.owned.remove(name);
        }
        self.generation = next;
        Ok(())
    }
}

/// The lock directory is also a private staging area on the destination
/// filesystem. A previous copy that cannot be restored is retained, never
/// silently cleaned up or taken over by a second writer.
pub(super) struct RootWriter {
    path: PathBuf,
    keep_previous: bool,
}
impl RootWriter {
    pub(super) fn acquire(root: &Path) -> io::Result<Self> {
        if directory(root)? != root {
            return Err(invalid_tree());
        }
        let path = root.join(".amateras-desktop-writer");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        Ok(Self {
            path,
            keep_previous: false,
        })
    }
    /// A reconciliation pass holds the same lock across multiple swaps.
    /// Never recycle a failed rollback's backup as another package's scratch space.
    pub(super) fn publish_tree(
        &mut self,
        target: &Path,
        expected: Option<&str>,
        tree: Option<&DesktopTree>,
    ) -> io::Result<()> {
        if self.keep_previous {
            return Err(invalid_tree());
        }
        let incoming = self.path.join("incoming");
        for path in [&incoming, &self.path.join("previous")] {
            if !absent(path)? {
                fs::remove_dir_all(path)?;
            }
        }
        if let Some(tree) = tree {
            tree.write(&incoming)?;
        }
        self.replace(target, expected, tree.map(|_| incoming.as_path()))
    }

    fn replace(
        &mut self,
        target: &Path,
        expected: Option<&str>,
        incoming: Option<&Path>,
    ) -> io::Result<()> {
        let previous = self.path.join("previous");
        if expected.is_some() {
            fs::rename(target, &previous)?;
            self.keep_previous = true;
        }
        let publish = || -> io::Result<()> {
            if let Some(digest) = expected {
                if DesktopTree::read(&previous, false)?.fingerprint() != digest {
                    return Err(invalid_tree());
                }
            }
            if let Some(ready) = incoming {
                if !absent(target)? {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                fs::rename(ready, target)?;
            }
            Ok(())
        };
        if let Err(err) = publish() {
            if self.keep_previous && absent(target)? {
                fs::rename(&previous, target)?;
                self.keep_previous = false;
            }
            return Err(err);
        }
        self.keep_previous = false;
        Ok(())
    }
}
fn absent(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}
impl Drop for RootWriter {
    fn drop(&mut self) {
        if !self.keep_previous {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
fn refused() -> AdmissionRefused {
    AdmissionRefused::Refused("desktop publication refused".into())
}

impl Publisher for DesktopPublisher<'_> {
    fn resolve_authorized_dir(&self, path: &Path) -> Result<PathBuf, AdmissionRefused> {
        if path != self.root {
            return Err(refused());
        }
        Ok(self.root.clone())
    }
    fn candidate_members(
        &self,
        _: Option<&Path>,
        _: &BTreeSet<String>,
        _: &BTreeSet<String>,
        _: &[PathBuf],
    ) -> Result<Vec<PathBuf>, AdmissionRefused> {
        Err(refused())
    }
    fn publish_explicit(&mut self, proposal: &Value) -> Result<(), AdmissionRefused> {
        if self.approved.take().as_ref() != Some(proposal) {
            return Err(refused());
        }
        self.commit(proposal).map_err(|_| refused())
    }
}
impl PluginHost for DesktopPublisher<'_> {
    fn snapshot(&self) -> Result<Value, &'static str> {
        self.inventory()
            .map_err(|_| "desktop inventory unavailable")
    }
    fn authorize(&mut self, proposal: &Value) -> bool {
        self.approved = None;
        if self.resolve_plan(proposal).is_err() || !(self.approve)(proposal) {
            return false;
        }
        self.approved = Some(proposal.clone());
        true
    }
}

#[cfg(test)]
#[path = "../tests/transfer/temp.rs"]
mod test_folder;

#[cfg(test)]
mod publication_tests {
    use super::*;
    fn interrupted_swap(changed: bool) {
        let dir = test_folder::Temp::new();
        let root = dir.0.canonicalize().unwrap();
        let target = root.join("bundle");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("plugin.js"), "old").unwrap();
        let digest = DesktopTree::read(&target, false).unwrap().fingerprint();
        let mut writer = RootWriter::acquire(&root).unwrap();
        let incoming = writer.path.join("incoming");
        if changed {
            fs::write(target.join("plugin.js"), "new user edit").unwrap();
            fs::create_dir(&incoming).unwrap();
        }
        assert!(writer
            .replace(&target, Some(&digest), Some(&incoming))
            .is_err());
        assert_eq!(
            fs::read_to_string(target.join("plugin.js")).unwrap(),
            if changed { "new user edit" } else { "old" }
        );
        drop(writer);
        assert_eq!(root.read_dir().unwrap().count(), 1)
    }
    #[test]
    fn restores_after_missing_staging_folder() {
        interrupted_swap(false)
    }
    #[test]
    fn restores_concurrent_edit_after_move() {
        interrupted_swap(true)
    }
}
