//! Explicit per-home context engine discovery. The built-in compressor
//! is handled by the caller and never resolves to a third-party registration.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
pub const BUILTIN_ENGINE: &str = "compressor";
pub fn normalize_engine_name(value: &str) -> &str {
    let s = value.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("default") || s.eq_ignore_ascii_case(BUILTIN_ENGINE) {
        BUILTIN_ENGINE
    } else {
        s
    }
}
pub fn configured_engine(config: &Value) -> &str {
    normalize_engine_name(config["context"]["engine"].as_str().unwrap_or_default())
}
#[derive(Clone, Debug)]
pub struct EngineSpec {
    pub name: String,
    pub description: String,
    pub directory: PathBuf,
    pub bundled: bool,
    pub available: bool,
}
#[derive(Default)]
pub struct EngineRegistry {
    engines: BTreeMap<String, EngineSpec>,
    disabled: BTreeSet<String>,
}
impl EngineRegistry {
    /// Only entries explicitly supplied by the profile host are candidates.
    pub fn register(&mut self, spec: EngineSpec) -> Result<bool, &'static str> {
        let name = spec.name.as_str();
        if normalize_engine_name(name) == BUILTIN_ENGINE
            || name.starts_with(['.', '_'])
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || spec.directory.file_name().and_then(|v| v.to_str()) != Some(name)
        {
            return Err("invalid engine name");
        }
        if self
            .engines
            .get(name)
            .is_some_and(|old| old.bundled || !spec.bundled)
        {
            return Ok(false);
        }
        self.engines.insert(name.to_owned(), spec);
        Ok(true)
    }
    pub fn set_disabled(&mut self, names: impl IntoIterator<Item = String>) {
        self.disabled = names.into_iter().collect()
    }
    pub fn is_turned_off(&self, name: &str) -> bool {
        self.engines
            .get(name)
            .is_some_and(|e| !e.bundled && self.disabled.contains(name))
    }
    pub fn find_engine_dir(&self, name: &str) -> Option<&Path> {
        self.engines.get(name).map(|e| e.directory.as_path())
    }
    pub fn discover_context_engines(&self) -> Vec<(&str, &str, bool)> {
        let mut engines: Vec<_> = self.engines.values().collect();
        engines.sort_by_key(|e| !e.bundled);
        engines
            .into_iter()
            .map(|e| {
                (
                    e.name.as_str(),
                    e.description.as_str(),
                    e.available && !self.is_turned_off(&e.name),
                )
            })
            .collect()
    }
    pub fn load_context_engine<E>(
        &self,
        name: &str,
        host: impl FnOnce(&EngineSpec) -> Option<E>,
    ) -> Option<E> {
        let name = normalize_engine_name(name);
        if name == BUILTIN_ENGINE || self.is_turned_off(name) {
            return None;
        }
        let spec = self.engines.get(name).filter(|e| e.available)?;
        host(spec)
    }
}
pub struct EngineCommand<H> {
    pub handler: H,
    pub description: String,
    pub plugin: String,
    pub args_hint: String,
}
pub struct EngineCollector<E, H> {
    pub engine: Option<E>,
    pub commands: BTreeMap<String, EngineCommand<H>>,
    name: String,
}
impl<E, H> EngineCollector<E, H> {
    pub fn new(name: &str) -> Self {
        Self {
            name: if name.is_empty() {
                "context_engine".into()
            } else {
                name.into()
            },
            engine: None,
            commands: BTreeMap::new(),
        }
    }
    pub fn register_context_engine(&mut self, engine: E) {
        self.engine = Some(engine)
    }
    pub fn register_command(
        &mut self,
        name: &str,
        handler: H,
        description: &str,
        args_hint: &str,
        reserved: impl FnOnce(&str) -> bool,
    ) -> bool {
        let name = name
            .trim()
            .trim_start_matches('/')
            .to_lowercase()
            .replace(' ', "-");
        if name.is_empty()
            || name.contains('/')
            || name.chars().any(char::is_control)
            || reserved(&name)
            || self.commands.contains_key(&name)
        {
            return false;
        }
        self.commands.insert(
            name,
            EngineCommand {
                handler,
                description: if description.is_empty() {
                    "Context engine command".into()
                } else {
                    description.into()
                },
                plugin: format!("context-engine:{}", self.name),
                args_hint: args_hint.trim().into(),
            },
        );
        true
    }
}

crate::hermes_cli::config::readers! {
    Config {
        context,
    }
    ContextCfg {
        engine,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Source {
        context_engine ["ContextEngine"],
        register_context_engine ["register_context_engine"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        context,
    }
    ContextCfg {
        engine,
    }
}
