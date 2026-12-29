//! Typed provider identity. No plugin discovery or environment access.
pub use crate::providers::{base::ProviderProfile, model::ModelProvider, Registry};
use std::sync::atomic::{AtomicBool, Ordering};
pub fn interrupted(flag: &AtomicBool) -> bool {
    flag.load(Ordering::Acquire)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Family {
    BrowserPageBackend,
    ModelProvider,
    BrowserProvider,
    ImageGenProvider,
    TtsProvider,
    TerminalEnvironmentProvider,
    TranscriptionProvider,
    VideoGenProvider,
    ProviderProfile,
    ContextEngine,
    ContextReferenceProvider,
    DelegationProvider,
    WebSearchProvider,
    ComputerUseProvider,
}
pub trait Provider {
    fn families(&self) -> &[Family];
    fn name(&self) -> &str;
    fn prefix(&self) -> Option<&str> {
        None
    }
}
impl Provider for ProviderProfile {
    fn families(&self) -> &[Family] {
        &[Family::ProviderProfile]
    }
    fn name(&self) -> &str {
        ProviderProfile::name(self)
    }
}
impl Provider for ModelProvider {
    fn families(&self) -> &[Family] {
        &[Family::ModelProvider]
    }
    fn name(&self) -> &str {
        &self.name
    }
}
pub fn is_provider(provider: &dyn Provider) -> bool {
    !provider.families().is_empty()
}
pub fn identity(provider: &dyn Provider) -> Result<(Family, &str), &'static str> {
    let [family] = provider.families() else {
        return Err("expected exactly one provider family");
    };
    let name = if *family == Family::ContextReferenceProvider {
        provider.prefix().unwrap_or("")
    } else {
        provider.name()
    }
    .trim();
    if name.is_empty() {
        return Err("empty provider identity");
    }
    Ok((*family, name))
}
