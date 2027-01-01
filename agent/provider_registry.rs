//! Provider names are global unless registration explicitly supplies a profile home.
use super::provider_base::ProviderBase;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};
pub fn lower_key(name: &str) -> String {
    name.trim().to_lowercase()
}
pub fn exact_key(name: &str) -> String {
    name.to_owned()
}
type Entries<P> = BTreeMap<String, Arc<P>>;
pub struct ProviderRegistry<P: ?Sized> {
    normalize: fn(&str) -> String,
    reserved: BTreeSet<String>,
    global: Entries<P>,
    scopes: BTreeMap<PathBuf, Entries<P>>,
    generation: u64,
    local: BTreeMap<PathBuf, u64>,
}
impl<P: ProviderBase + ?Sized> ProviderRegistry<P> {
    pub fn new(normalize: fn(&str) -> String, reserved: &[&str]) -> Self {
        Self {
            normalize,
            reserved: reserved.iter().map(|s| normalize(s)).collect(),
            global: BTreeMap::new(),
            scopes: BTreeMap::new(),
            generation: 0,
            local: BTreeMap::new(),
        }
    }
    fn bump(&mut self, home: Option<&Path>) {
        let count = match home {
            Some(p) => self.local.entry(p.to_owned()).or_default(),
            None => &mut self.generation,
        };
        *count = count.wrapping_add(1);
    }
    pub fn register(
        &mut self,
        provider: Arc<P>,
        home: Option<&Path>,
    ) -> Result<bool, &'static str> {
        if provider.name().trim().is_empty() {
            return Err("empty provider name");
        }
        let key = (self.normalize)(provider.name());
        if self.reserved.contains(&key) {
            return Ok(false);
        }
        let target = match home {
            Some(p) => self.scopes.entry(p.to_owned()).or_default(),
            None => &mut self.global,
        };
        target.insert(key, provider);
        self.bump(home);
        Ok(true)
    }
    pub fn merged(&self, home: &Path) -> Entries<P> {
        let mut result = self.global.clone();
        if let Some(e) = self.scopes.get(home) {
            result.extend(e.clone())
        }
        result
    }
    pub fn list_providers(&self, home: &Path) -> Vec<Arc<P>> {
        let mut all: Vec<_> = self.merged(home).into_values().collect();
        all.sort_by(|a, b| a.name().cmp(b.name()));
        all
    }
    pub fn get_provider(&self, name: &str, home: &Path) -> Option<Arc<P>> {
        let k = (self.normalize)(name);
        self.scopes
            .get(home)
            .and_then(|e| e.get(&k))
            .or_else(|| self.global.get(&k))
            .cloned()
    }
    pub fn registry_generation(&self, home: &Path) -> (u64, u64) {
        (self.generation, self.local.get(home).copied().unwrap_or(0))
    }
    pub fn snapshot_registration(&self, name: &str, home: Option<&Path>) -> Option<Arc<P>> {
        let map = match home {
            Some(p) => self.scopes.get(p)?,
            None => &self.global,
        };
        map.get(&(self.normalize)(name)).cloned()
    }
    pub fn restore_registration(
        &mut self,
        name: &str,
        current: &Arc<P>,
        previous: Option<Arc<P>>,
        home: Option<&Path>,
    ) -> bool {
        let key = (self.normalize)(name);
        let map = match home {
            Some(p) => {
                let Some(e) = self.scopes.get_mut(p) else {
                    return false;
                };
                e
            }
            None => &mut self.global,
        };
        if !map.get(&key).is_some_and(|v| Arc::ptr_eq(v, current)) {
            return false;
        }
        if let Some(old) = previous {
            map.insert(key, old);
        } else {
            map.remove(&key);
        }
        if map.is_empty() {
            if let Some(p) = home {
                self.scopes.remove(p);
            }
        }
        self.bump(home);
        true
    }
    #[cfg(test)]
    pub fn reset_for_tests(&mut self) {
        self.global.clear();
        self.scopes.clear();
        self.local.clear();
        self.bump(None);
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        provider,
    }
}
