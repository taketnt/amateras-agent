use super::delegation_registry::Registry;
use serde_json::Value;
use std::collections::BTreeSet;
pub struct BackendInfo {
    pub name: String,
    pub label: String,
    pub description: String,
    pub available: bool,
    pub reason: String,
    pub route_keys: Vec<String>,
}
pub fn list_backends(registry: &Registry) -> Vec<BackendInfo> {
    registry
        .names()
        .map(|name| {
            let provider = registry.get(name);
            let reason = registry.backend_status(name).err().unwrap_or_default();
            BackendInfo {
                name: name.into(),
                label: provider.map_or(name, |p| p.label()).into(),
                description: provider.map_or("", |p| p.summary()).into(),
                available: reason.is_empty(),
                reason: reason.into(),
                route_keys: provider.map_or_else(Vec::new, |p| {
                    p.route_keys().iter().map(|v| v.to_string()).collect()
                }),
            }
        })
        .collect()
}
fn delegate_def(defs: &[Value]) -> Option<&Value> {
    defs.iter()
        .find(|t| t["function"]["name"] == "delegate_task")
}
#[derive(Default)]
pub struct BackendSelection {
    pinned: String,
    rebuild: BTreeSet<String>,
}
impl BackendSelection {
    pub fn adopt_built_backend(&mut self, live: &[Value], built: &[Value], backend: &str) {
        if delegate_def(live) == delegate_def(built) {
            self.pinned = backend.to_owned();
        }
    }
    pub fn pinned_backend(&self) -> &str {
        &self.pinned
    }
    pub fn set_global_backend(
        &mut self,
        registry: &Registry,
        name: &str,
        apply_to: Option<&str>,
        managed: bool,
        persist: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        if managed {
            return Err("managed configuration".into());
        }
        if apply_to.is_some_and(|s| s.trim().is_empty()) {
            return Err("missing session key".into());
        }
        let key = name.trim().to_ascii_lowercase();
        registry.backend_status(&key)?;
        persist(&key)?;
        if let Some(session) = apply_to {
            self.rebuild.insert(session.to_owned());
        }
        Ok(())
    }
    pub fn apply_requested_tool_rebuild(
        &mut self,
        session: &str,
        rebuild: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        if !self.rebuild.contains(session) {
            return Ok(false);
        }
        rebuild()?;
        self.rebuild.remove(session);
        Ok(true)
    }
}

crate::hermes_cli::config::readers! {
    UserConfig {
        delegation,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BackendInfo {
        name,
        label,
        description,
        available,
        reason => "",
        route_keys => [],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    UserConfig {
        delegation,
    }
}

crate::native::inputs::assign! {
    Section {
        set_backend ["backend"],
    }
}
