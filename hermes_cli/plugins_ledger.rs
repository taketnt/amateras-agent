//! Registration ownership is scoped to a single profile and loader.
use super::{plugins_load_guard::LoadGuard, plugins_manifest::PluginManifest};
use std::collections::{BTreeMap, BTreeSet};

type Callback = Box<dyn FnOnce() -> Result<(), String> + Send>;

pub struct PluginRegistration {
    pub kind: String,
    pub key: String,
    pub plugin_key: String,
    pub persistent: bool,
    pub hold_stream: bool,
    release: Option<Callback>,
    publish: Option<Callback>,
}

impl PluginRegistration {
    pub fn new(
        manifest: &PluginManifest,
        kind: &str,
        key: &str,
        release: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Self {
        Self {
            kind: kind.into(),
            key: key.into(),
            plugin_key: manifest.key.clone(),
            persistent: false,
            hold_stream: false,
            release: Some(Box::new(release)),
            publish: None,
        }
    }

    pub fn stage(&mut self, publish: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.publish = Some(Box::new(publish));
    }

    pub fn active(&self) -> bool {
        self.release.is_some()
    }

    pub fn dispose(&mut self) -> Result<(), String> {
        self.publish = None;
        let Some(release) = self.release.take() else {
            return Ok(());
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(release))
            .map_err(|_| "plugin cleanup failed".to_owned())?
    }
}

#[derive(Default)]
pub struct PluginLedger {
    loaded: BTreeMap<String, String>,
    registrations: Vec<PluginRegistration>,
    parked: Vec<PluginRegistration>,
    pub unload_generation: u64,
    pub failed_releases: usize,
}

impl PluginLedger {
    pub fn track(
        &mut self,
        guard: &LoadGuard,
        manifest: &PluginManifest,
        registration: PluginRegistration,
    ) -> bool {
        let mut slot = Some(registration);
        if slot
            .as_ref()
            .is_some_and(|r| r.plugin_key == manifest.key && r.active())
            && guard
                .register("register_plugin", || {
                    self.loaded
                        .insert(manifest.key.clone(), manifest.name.clone());
                    if let Some(r) = slot.take() {
                        self.registrations.push(r);
                    }
                })
                .is_some()
        {
            return true;
        }
        if let Some(mut r) = slot {
            self.release(&mut r);
        }
        false
    }

    pub fn publish_staged_registrations(&mut self, key: &str) -> Result<(), String> {
        for r in &mut self.registrations {
            if r.plugin_key == key && r.active() {
                if let Some(publish) = r.publish.take() {
                    publish()?;
                }
            }
        }
        Ok(())
    }

    fn release(&mut self, r: &mut PluginRegistration) {
        if r.dispose().is_err() {
            self.failed_releases += 1;
        }
    }

    pub fn owns(&self, kind: &str, key: &str) -> bool {
        self.registrations
            .iter()
            .any(|r| r.active() && r.kind == kind && r.key == key)
    }

    pub fn evict_stale_persistent_registrations(&mut self) {
        for mut r in std::mem::take(&mut self.parked).into_iter().rev() {
            let replaced = self.registrations.iter().any(|new| {
                new.active() && new.persistent && new.kind == r.kind && new.key == r.key
            });
            if !replaced {
                self.release(&mut r);
            }
        }
    }

    pub fn unload(&mut self, plugin: Option<&str>) -> bool {
        let mut targets = BTreeSet::new();
        if let Some(key) = plugin {
            if self.loaded.contains_key(key) {
                targets.insert(key.to_owned());
            } else {
                for (k, n) in &self.loaded {
                    if n == key {
                        targets.insert(k.clone());
                    }
                }
            }
        } else {
            self.unload_generation += 1;
            targets.extend(self.loaded.keys().cloned());
        }
        let found = !targets.is_empty();
        self.loaded.retain(|k, _| !targets.contains(k));
        let mut release = Vec::new();
        for r in std::mem::take(&mut self.registrations) {
            if !targets.contains(&r.plugin_key) {
                self.registrations.push(r);
            } else if plugin.is_none() && r.persistent {
                self.parked.push(r);
            } else {
                release.push(r);
            }
        }
        for r in release.iter_mut().rev() {
            self.release(r);
        }
        found
    }

    pub fn finalize(&mut self, stop_workers: impl FnOnce()) {
        self.unload(None);
        self.evict_stale_persistent_registrations();
        stop_workers();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn reverse_release_continues_after_failure() {
        let m = super::super::plugins_manifest::parse_manifest(serde_json::json!({}), "demo", "")
            .unwrap();
        let mut ledger = PluginLedger::default();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let gate = LoadGuard::default();
        for i in 0..3 {
            let out = calls.clone();
            let r = PluginRegistration::new(&m, "tool", "demo", move || {
                out.lock().unwrap().push(i);
                if i == 1 {
                    Err("failed".into())
                } else {
                    Ok(())
                }
            });
            assert!(ledger.track(&gate, &m, r));
        }
        assert!(ledger.unload(Some("demo")));
        assert!(!ledger.unload(Some("demo")));
        assert_eq!(*calls.lock().unwrap(), [2, 1, 0]);
        assert_eq!(ledger.failed_releases, 1);
    }
}
