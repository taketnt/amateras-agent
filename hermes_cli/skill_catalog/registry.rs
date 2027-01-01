//! Scoped publication. Host policy must read the current configuration for
//! the supplied scope, never an ambient process-wide profile.
use super::identity::{source_id, Descriptor};
use super::provider::SkillCatalogProvider;
use std::sync::{Arc, RwLock};

#[derive(Clone, Debug)]
pub struct Manifest {
    pub key: String,
    pub capabilities: Vec<String>,
}
pub struct Grant {
    pub action: String,
    pub enabled: bool,
    pub catalog_granted: bool,
}
pub type Policy = dyn Fn(&str, &Manifest) -> Option<Grant> + Send + Sync;
pub type Provider = Arc<dyn SkillCatalogProvider>;
pub struct Entry {
    pub source_id: String,
    pub plugin_key: String,
    pub descriptor: Descriptor,
    pub scope: String,
    pub manifest: Manifest,
    pub(super) provider: Provider,
    policy: Arc<Policy>,
}
impl Entry {
    pub fn authorized(&self) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (self.policy)(&self.scope, &self.manifest).is_some_and(|g| {
                matches!(g.action.as_str(), "load" | "load_now") && g.enabled && g.catalog_granted
            })
        }))
        .unwrap_or(false)
    }
}
pub fn registration_key(
    manifest: &Manifest,
    descriptor: &Descriptor,
) -> Result<String, &'static str> {
    source_id(
        &manifest.key,
        &Descriptor::from_wire(&descriptor.to_wire())?.name,
    )
}
pub fn admission_error(manifest: &Manifest) -> &'static str {
    if manifest.capabilities.iter().any(|c| c == "skills.catalog") {
        ""
    } else {
        "Catalog capability is not declared."
    }
}
#[derive(Default)]
pub struct Registry {
    rows: RwLock<Vec<(Arc<Entry>, bool)>>,
}
impl Registry {
    pub fn register_catalog(
        &self,
        scope: &str,
        manifest: Manifest,
        descriptor: Descriptor,
        provider: Provider,
        policy: Arc<Policy>,
    ) -> Result<String, &'static str> {
        let id = registration_key(&manifest, &descriptor)?;
        let e = Entry {
            source_id: id.clone(),
            plugin_key: manifest.key.clone(),
            descriptor,
            scope: scope.into(),
            manifest,
            provider,
            policy,
        };
        if scope.is_empty() || !admission_error(&e.manifest).is_empty() || !e.authorized() {
            return Err("Catalog capability must be declared and granted.");
        }
        let mut rows = self
            .rows
            .write()
            .map_err(|_| "Catalog registry unavailable.")?;
        if rows
            .iter()
            .any(|(r, _)| r.scope == scope && r.source_id == id)
        {
            return Err("Catalog already registered.");
        }
        rows.push((Arc::new(e), false));
        Ok(id)
    }
    pub fn snapshot_registration(&self, scope: &str, key: &str) -> Option<Provider> {
        self.rows
            .read()
            .ok()?
            .iter()
            .find(|(r, _)| r.scope == scope && r.source_id == key)
            .map(|(r, _)| r.provider.clone())
    }
    pub fn restore_registration(&self, scope: &str, key: &str, current: &Provider) -> bool {
        let Ok(mut rows) = self.rows.write() else {
            return false;
        };
        let Some(i) = rows.iter().position(|(r, _)| {
            r.scope == scope && r.source_id == key && Arc::ptr_eq(&r.provider, current)
        }) else {
            return false;
        };
        let removed = rows.remove(i);
        drop(rows);
        drop(removed);
        true
    }
    pub fn publish(&self, scope: &str, key: &str) -> bool {
        let Ok(mut rows) = self.rows.write() else {
            return false;
        };
        let Some((_, ready)) = rows
            .iter_mut()
            .find(|(r, _)| r.scope == scope && r.source_id == key)
        else {
            return false;
        };
        *ready = true;
        true
    }
    pub fn snapshot(&self, scope: &str) -> Vec<Arc<Entry>> {
        let Ok(rows) = self.rows.read() else {
            return vec![];
        };
        rows.iter()
            .filter(|(r, ready)| *ready && r.scope == scope)
            .map(|(r, _)| r.clone())
            .collect()
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        plugins,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        plugins || {},
    }
    Plugin {
        enabled,
    }
    Section {
        disabled || [],
        enabled,
        entries || {},
    }
}

crate::native::inputs::checks! {
    Plugin {
        enabled_is_not_false ["enabled"] ne => false,
    }
}
