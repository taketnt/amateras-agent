//! A trusted isolated runner must consume only the bytes it has verified.
use super::{
    exec_workspace::{digest, Pins, WorkspaceSnapshot, LOADED_FILES},
    launcher::BrowserApproval,
};
use serde_json::json;
use std::collections::BTreeSet;
pub struct ApprovalCheck<'a> {
    pins: &'a Pins,
    read: BTreeSet<String>,
}
impl ApprovalCheck<'_> {
    pub fn as_approved(&mut self, name: &str, data: &[u8]) -> Result<(), &'static str> {
        if !LOADED_FILES.contains(&name)
            || self.pins.get(name).and_then(Option::as_ref) != Some(&digest(data))
        {
            return Err("browser workspace changed");
        }
        self.read.insert(name.to_owned());
        Ok(())
    }
    pub fn require_read(&self) -> Result<(), &'static str> {
        if self
            .pins
            .iter()
            .any(|(k, v)| v.is_some() && !self.read.contains(k))
        {
            return Err("approved browser workspace file is missing");
        }
        Ok(())
    }
}
/// Environment files and Python helpers are pinned for change detection only.
/// This runner never imports them, executes a shell or inherits credentials.
pub fn run<T>(
    approval: &mut BrowserApproval<'_>,
    task: &str,
    snapshot: &WorkspaceSnapshot,
    action: &str,
    host: impl FnOnce(&str, &str) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    if task.trim().is_empty() || !matches!(action, "start_isolated" | "stop_isolated" | "snapshot")
    {
        return Err("unknown isolated harness operation");
    }
    approval.gate.authorize(approval.ctx,"browser_harness",&json!({"task":task,"operation":action,
        "workspace":snapshot.root().to_str().ok_or("invalid workspace path")?,"pins":snapshot.digests()}))?;
    if !snapshot.unchanged_in(snapshot.root()) {
        return Err("browser workspace changed after approval");
    }
    host(task, action)
}
pub fn approval_check(snapshot: &WorkspaceSnapshot) -> ApprovalCheck<'_> {
    ApprovalCheck {
        pins: snapshot.digests(),
        read: BTreeSet::new(),
    }
}
