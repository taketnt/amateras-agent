use super::delegation_provider::DelegationProvider;
use serde_json::Value;
use std::collections::BTreeMap;
pub const DEFAULT_BACKEND: &str = "default";
pub fn configured_backend(config: &Value) -> String {
    config["backend"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_BACKEND)
        .to_ascii_lowercase()
}
pub struct Registry {
    providers: BTreeMap<String, Box<dyn DelegationProvider>>,
}
impl Default for Registry {
    fn default() -> Self {
        crate::plugins::delegation::default::__init__::register(|provider| {
            let builtin: Box<dyn DelegationProvider> = Box::new(provider);
            Self {
                providers: BTreeMap::from([(builtin.name().to_owned(), builtin)]),
            }
        })
    }
}
impl Registry {
    pub fn register(&mut self, provider: Box<dyn DelegationProvider>) -> Result<(), &'static str> {
        let key = provider.name().to_ascii_lowercase();
        if key.len() > 64
            || !key
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err("invalid backend name");
        }
        if self.providers.contains_key(&key) {
            return Err("duplicate delegation provider");
        }
        self.providers.insert(key, provider);
        Ok(())
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(DEFAULT_BACKEND).chain(
            self.providers
                .keys()
                .map(String::as_str)
                .filter(|s| *s != DEFAULT_BACKEND),
        )
    }
    pub fn get(&self, name: &str) -> Option<&dyn DelegationProvider> {
        self.providers
            .get(&name.trim().to_ascii_lowercase())
            .map(Box::as_ref)
    }
    pub fn backend_status(&self, name: &str) -> Result<&dyn DelegationProvider, &'static str> {
        let provider = self.get(name).ok_or("delegation backend not registered")?;
        if !provider.is_available() {
            return Err("delegation backend unavailable");
        }
        Ok(provider)
    }
    pub fn get_active_provider(
        &self,
        config: &Value,
    ) -> Result<&dyn DelegationProvider, &'static str> {
        self.backend_status(&configured_backend(config))
    }
}

crate::hermes_cli::config::readers! {
    Config {
        backend,
    }
}

crate::native::patterns::compiled!(BUNDLED_NAME_PATTERN, r#"^[a-z0-9][a-z0-9_-]{0,63}$"#);

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        backend,
    }
}
