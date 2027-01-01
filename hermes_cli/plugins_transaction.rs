//! Recoverable publication of an already staged, locally authorized plugin.
use super::{
    plugins_admission::{AdmissionRefused, Publisher},
    plugins_manifest::{version_satisfies, PluginManifest, SUPPORTED_MANIFEST_VERSION},
};
use serde_json::{json, Value};
use std::path::Path;

type Result<T> = std::result::Result<T, AdmissionRefused>;

pub struct Update<'a> {
    pub target: &'a Path,
    pub staged: &'a Path,
    pub old_metadata: &'a Value,
    pub new_metadata: &'a Value,
    pub manifest: &'a PluginManifest,
    pub expected_digest: Option<&'a str>,
    pub staged_digest: &'a str,
    pub runtime_version: &'a str,
}

pub trait PublicationHost: Publisher {
    /// A full tree digest. None means a verified absent destination.
    fn tree_digest(&self, path: &Path) -> Result<Option<String>>;
    fn inspect_staged(&self, update: &Update<'_>) -> Result<()>;
    fn active(&self, path: &Path, target: &Path) -> Result<bool>;
    fn approve(&self, update: &Update<'_>, turning_on: bool) -> bool;
    /// Check the exact staged inputs and dependencies without installing packages.
    fn dependencies_ready(&self, update: &Update<'_>) -> Result<bool>;
    fn recover_locked(&mut self, project: &Path, row: &Value, journal: &Path) -> Result<()>;
}

fn refuse(reason: &str) -> AdmissionRefused {
    AdmissionRefused::Refused(reason.into())
}

pub fn consent_turning_on(current: bool, staged: bool, explicitly_approved: bool) -> Result<()> {
    if !current && staged && !explicitly_approved {
        return Err(refuse("plugin activation requires explicit approval"));
    }
    Ok(())
}

pub fn recover_plugin_publication(
    host: &mut impl PublicationHost,
    project: &Path,
    row: &Value,
    journal: &Path,
) -> Result<()> {
    let project = host.resolve_authorized_dir(project)?;
    if !row.is_object()
        || journal.is_symlink()
        || !journal.is_file()
        || !journal
            .canonicalize()
            .is_ok_and(|p| p.starts_with(&project))
    {
        return Err(refuse("invalid publication journal"));
    }
    host.recover_locked(&project, row, journal)
}

fn check_digests(host: &impl PublicationHost, update: &Update<'_>) -> Result<()> {
    if update.staged_digest.is_empty()
        || host.tree_digest(update.target)?.as_deref() != update.expected_digest
        || host.tree_digest(update.staged)?.as_deref() != Some(update.staged_digest)
    {
        return Err(AdmissionRefused::SelectionRaced(
            "plugin files changed before publication".into(),
        ));
    }
    Ok(())
}

/// Both tree digests and metadata must be checked again by the publisher
/// under its install lock before writing a recovery journal and swapping.
pub fn publish_plugin(host: &mut impl PublicationHost, update: &Update<'_>) -> Result<bool> {
    let u = update;
    let target_name = u
        .target
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| refuse("missing name"))?;
    if u.staged.is_symlink()
        || u.target.is_symlink()
        || u.staged == u.target
        || u.staged.parent() != u.target.parent()
        || !u.staged.is_dir()
        || u.manifest.name != target_name
        || !u.old_metadata.is_object()
        || !u.new_metadata.is_object()
        || !u
            .staged
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".install-") || n.starts_with(".update-"))
    {
        return Err(refuse("invalid plugin publication paths or metadata"));
    }
    let parent = u
        .target
        .parent()
        .ok_or_else(|| refuse("missing plugin root"))?;
    if host.resolve_authorized_dir(parent)? != parent
        || host.resolve_authorized_dir(u.staged)? != u.staged
    {
        return Err(refuse("publication path is not canonical"));
    }
    let data = &u.manifest.data;
    if data.get("manifest_version").is_some_and(|n| {
        n.as_u64()
            .is_none_or(|v| !(1..=SUPPORTED_MANIFEST_VERSION).contains(&v))
    }) || !version_satisfies(
        data["requires_hermes"].as_str().unwrap_or_default(),
        u.runtime_version,
    ) {
        return Err(refuse("incompatible plugin manifest"));
    }
    check_digests(host, u)?;
    host.inspect_staged(u)?;
    let current = u.expected_digest.is_some() && host.active(u.target, u.target)?;
    let next = host.active(u.staged, u.target)?;
    let approved = host.approve(u, !current && next);
    consent_turning_on(current, next, approved)?;
    if !approved || !host.dependencies_ready(u)? {
        return Err(refuse(
            "publication is unapproved or dependencies are unavailable",
        ));
    }
    check_digests(host, u)?;
    if u.expected_digest == Some(u.staged_digest) {
        return Ok(false);
    }
    host.publish_explicit(&json!({
        "staged":u.staged,"target":u.target,"target_digest":u.expected_digest,
        "staged_digest":u.staged_digest,"old_metadata":u.old_metadata,"new_metadata":u.new_metadata,
        "active":next
    }))?;
    Ok(true)
}

pub fn update_plugin(host: &mut impl PublicationHost, update: &Update<'_>) -> Result<bool> {
    if update.expected_digest.is_none() {
        return Err(refuse("update requires a prior revision"));
    }
    publish_plugin(host, update)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pinned,
        source || "",
        update_url,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        name,
    }
}

crate::native::inputs::required! {
    Record {
        update_url,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Feed {
        artifacts || {},
    }
}

crate::native::inputs::edits! {
    Record {
        pop_catalog_name remove ["catalog_name"] => null,
        pop_catalog_tier remove ["catalog_tier"] => null,
    }
}

crate::native::inputs::assign! {
    Record {
        set_revision ["revision"],
    }
}

crate::native::inputs::checks! {
    Record {
        has_update_url ["update_url"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implicit_activation_cannot_skip_consent() {
        assert!(consent_turning_on(false, true, false).is_err());
        assert!(consent_turning_on(false, true, true).is_ok());
        assert!(consent_turning_on(true, true, false).is_ok());
        assert!(consent_turning_on(false, false, false).is_ok());
    }
}
