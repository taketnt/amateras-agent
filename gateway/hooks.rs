//! Per-profile event handlers. Discovery does not import or execute code from disk.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, RwLock},
};
pub type HookResult = Result<Option<Value>, &'static str>;
pub type Handler =
    Arc<dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = HookResult> + Send>> + Send + Sync>;
pub fn sync_handler(
    handle: impl Fn(&str, &Value) -> HookResult + Send + Sync + 'static,
) -> Handler {
    Arc::new(move |name, context| Box::pin(std::future::ready(handle(&name, &context))))
}
#[derive(Default)]
pub struct HookRegistry {
    handlers: BTreeMap<String, Vec<Handler>>,
    loaded: Vec<Value>,
}
impl HookRegistry {
    pub fn loaded_hooks(&self) -> &[Value] {
        &self.loaded
    }
    pub fn register(
        &mut self,
        dir: &Path,
        manifest: &Value,
        handle: Handler,
    ) -> Result<(), &'static str> {
        let name = manifest["name"]
            .as_str()
            .or_else(|| dir.file_name()?.to_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or("invalid hook name")?;
        let events = manifest["events"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("no events declared")?;
        let mut seen = Vec::new();
        for item in events {
            let event = item
                .as_str()
                .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
                .ok_or("invalid hook event")?;
            if !seen.contains(&event) {
                seen.push(event)
            }
        }
        for &event in &seen {
            self.handlers
                .entry(event.into())
                .or_default()
                .push(handle.clone())
        }
        self.loaded.push(json!({"name":name,"path":dir,"description":manifest["description"].as_str().unwrap_or(""),"events":seen}));
        Ok(())
    }
    /// Supplies the manifest text to the host's safe YAML decoder and trusted Rust handler resolver.
    pub fn discover_and_load(
        home: &Path,
        mut resolve: impl FnMut(&Path, &str) -> Option<(Value, Handler)>,
    ) -> Self {
        let mut registry = Self::default();
        let root = home.join("hooks");
        if root.is_symlink() {
            return registry;
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            return registry;
        };
        let mut dirs: Vec<_> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let path = dir.join("HOOK.yaml");
            if !path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 1_048_576)
            {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            if let Some((manifest, handle)) = resolve(&dir, text.trim_start_matches('\u{feff}')) {
                let _ = registry.register(&dir, &manifest, handle);
            }
        }
        registry
    }
    pub fn resolve_handlers(&self, event: &str) -> Vec<Handler> {
        let mut list = self.handlers.get(event).cloned().unwrap_or_default();
        if let Some((prefix, suffix)) = event.split_once(':') {
            if suffix != "*" {
                if let Some(extra) = self.handlers.get(&format!("{prefix}:*")) {
                    list.extend(extra.iter().cloned())
                }
            }
        }
        list
    }
    pub async fn emit_collect(&self, event: &str, context: Option<&Value>) -> Vec<Value> {
        let mut result = vec![];
        let payload = context.cloned().unwrap_or_else(|| json!({}));
        for handler in self.resolve_handlers(event) {
            if let Ok(Some(value)) = handler(event.into(), payload.clone()).await {
                if !value.is_null() {
                    result.push(value)
                }
            }
        }
        result
    }
    pub async fn emit(&self, event: &str, context: Option<&Value>) {
        let _ = self.emit_collect(event, context).await;
    }
}
#[derive(Default)]
pub struct ProfileHookRegistries(RwLock<BTreeMap<PathBuf, Arc<HookRegistry>>>);
impl ProfileHookRegistries {
    pub fn active(
        &self,
        home: &Path,
        load: impl FnOnce(&Path) -> HookRegistry,
    ) -> std::io::Result<Arc<HookRegistry>> {
        let key = home.canonicalize()?;
        if let Some(registry) = self.0.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(registry.clone());
        }
        let registry = Arc::new(load(&key));
        Ok(self
            .0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key)
            .or_insert(registry)
            .clone())
    }
    pub fn invalidate(&self, home: &Path) -> std::io::Result<bool> {
        let key = home.canonicalize()?;
        Ok(self
            .0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key)
            .is_some())
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        description => "",
        events => [],
    }
}
