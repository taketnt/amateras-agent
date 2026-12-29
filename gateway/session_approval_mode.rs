//! Poll configuration versions per serving profile without sharing its settings.
use crate::approval::context::normalize_approval_mode;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::SystemTime;

type Signature = Option<(SystemTime, u64)>;
fn signature(directory: &Path) -> Signature {
    let meta = directory.join("config.yaml").metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}
pub fn profile_approval_mode(approvals: &Value) -> &'static str {
    normalize_approval_mode(&approvals["mode"])
}
#[derive(Default)]
pub struct ApprovalModeWatcher {
    seen: HashMap<String, (Option<(Signature, Signature)>, String)>,
}
pub struct ServingProfile<'a> {
    pub id: &'a str,
    pub directory: &'a Path,
    pub subscribers: &'a [&'a str],
}
pub fn publish_approval_mode<E>(
    profile: &ServingProfile<'_>,
    mode: &str,
    mut repaint: impl FnMut(&str, &str, &str) -> Result<(), E>,
) -> Vec<E> {
    profile
        .subscribers
        .iter()
        .filter_map(|sid| repaint(profile.id, sid, mode).err())
        .collect()
}
impl ApprovalModeWatcher {
    pub fn note_approval_mode(&mut self, id: &str, mode: &str) {
        self.seen.insert(id.to_owned(), (None, mode.to_owned()));
    }
    /// Call on the gateway owner loop. One failed profile does not block others.
    pub fn poll_approval_modes<E>(
        &mut self,
        profiles: &[ServingProfile<'_>],
        managed: Option<&Path>,
        mut read: impl FnMut(&str) -> Result<Value, E>,
        mut repaint: impl FnMut(&str, &str, &str) -> Result<(), E>,
    ) -> Vec<E> {
        let global = managed.and_then(signature);
        let mut errors = vec![];
        let mut served = HashSet::new();
        for profile in profiles {
            served.insert(profile.id);
            let stamp = Some((signature(profile.directory), global));
            if self
                .seen
                .get(profile.id)
                .is_some_and(|(old, _)| *old == stamp)
            {
                continue;
            }
            let approvals = match read(profile.id) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            let mode = profile_approval_mode(&approvals);
            if self
                .seen
                .insert(profile.id.to_owned(), (stamp, mode.into()))
                .is_some_and(|(_, old)| old != mode)
            {
                errors.extend(publish_approval_mode(profile, mode, &mut repaint))
            }
        }
        self.seen.retain(|id, _| served.contains(id.as_str()));
        errors
    }
}
