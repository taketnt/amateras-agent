//! Catalog slots belonging to one facade. A routed profile starts cold even
//! when it uses the same directory as the launch profile.
use crate::providers::Registry;
use std::collections::BTreeMap;
use std::sync::RwLock;

type Slots<T> = BTreeMap<(Option<String>, String), T>;

pub struct ProfileCache<T> {
    slots: RwLock<Slots<T>>,
}

impl<T> Default for ProfileCache<T> {
    fn default() -> Self {
        Self {
            slots: RwLock::new(BTreeMap::new()),
        }
    }
}

fn key(home: Option<&Registry>, attr: &str) -> (Option<String>, String) {
    let scope = home.map(|registry| registry.bound_registry_key().0.to_owned());
    (scope, attr.to_owned())
}

impl<T> ProfileCache<T> {
    pub fn profile_slot_set(&self, home: Option<&Registry>, attr: &str, value: T) {
        self.slots
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key(home, attr), value);
    }

    pub fn profile_slot_get(&self, home: Option<&Registry>, attr: &str, default: T) -> T
    where
        T: Clone,
    {
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key(home, attr))
            .cloned()
            .unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_homes_never_inherit_launch_state() {
        let a = Registry::for_home("/a", false);
        let b = Registry::for_home("/b", false);
        let slots = ProfileCache::default();
        slots.profile_slot_set(None, "models", Some(1));
        assert_eq!(slots.profile_slot_get(Some(&a), "models", None), None);
        slots.profile_slot_set(Some(&a), "models", Some(2));
        assert_eq!(slots.profile_slot_get(Some(&a), "models", None), Some(2));
        assert_eq!(slots.profile_slot_get(Some(&b), "models", None), None);
        assert_eq!(slots.profile_slot_get(None, "models", None), Some(1));
    }
}
