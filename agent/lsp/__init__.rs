use super::manager::{Key, Service};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
#[derive(Default)]
pub struct Services(HashMap<PathBuf, Service>);
impl Services {
    pub fn get_service(
        &mut self,
        home: &Path,
        enabled: bool,
        create: impl FnOnce() -> std::io::Result<Service>,
    ) -> std::io::Result<Option<&mut Service>> {
        if !enabled {
            return Ok(None);
        }
        use std::collections::hash_map::Entry;
        Ok(Some(match self.0.entry(home.to_owned()) {
            Entry::Vacant(e) => e.insert(create()?),
            Entry::Occupied(e) => e.into_mut(),
        }))
    }
    pub fn release_workspace(&mut self, home: &Path, root: &Path) -> Vec<(Key, serde_json::Value)> {
        self.0
            .get_mut(home)
            .map(|s| s.release_workspace(root))
            .unwrap_or_default()
    }
    pub fn shutdown_service(&mut self, home: &Path) -> Vec<(Key, serde_json::Value)> {
        self.0
            .remove(home)
            .map(|mut s| s.shutdown())
            .unwrap_or_default()
    }
}
