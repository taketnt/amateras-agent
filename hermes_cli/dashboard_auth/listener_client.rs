//! Scoped verifier selection, without process-global client state.
use super::{base::Principal, registry::Registry};
pub struct ListenerClient<'a> {
    registry: &'a Registry,
    provider: &'a str,
}
impl<'a> ListenerClient<'a> {
    pub fn new(registry: &'a Registry, provider: &'a str) -> Option<Self> {
        registry
            .entries()
            .any(|(name, _)| name == provider)
            .then_some(Self { registry, provider })
    }
    pub fn verify(&self, credential: &str) -> Result<Principal, u16> {
        self.registry.verify(self.provider, credential)
    }
    pub fn current(&self) -> &str {
        self.provider
    }
}
