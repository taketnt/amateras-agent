//! Resolve registered provider handles only. Selection has no activation side effects.
use super::{browser_provider::BrowserProvider, provider_registry::ProviderRegistry};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::Arc,
};

pub const LEGACY_PREFERENCE: [&str; 2] = ["browser-use", "browserbase"];
pub type BrowserRegistry = ProviderRegistry<dyn BrowserProvider>;

pub fn new_registry() -> BrowserRegistry {
    ProviderRegistry::new(|name| name.trim().to_owned(), &[])
}

pub fn resolve(
    registry: &BrowserRegistry,
    home: &Path,
    configured: Option<&str>,
) -> Option<Arc<dyn BrowserProvider>> {
    let snapshot = registry.merged(home);
    if configured == Some("local") {
        return None;
    }
    if let Some(provider) = configured
        .filter(|s| !s.is_empty())
        .and_then(|key| snapshot.get(key))
    {
        return Some(Arc::clone(provider));
    }
    LEGACY_PREFERENCE
        .iter()
        .filter_map(|name| snapshot.get(*name))
        .find(|provider| {
            catch_unwind(AssertUnwindSafe(|| provider.is_available())).unwrap_or(false)
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{
        browser_provider::{SessionError, SessionMetadata},
        provider_base::ProviderBase,
    };

    struct Provider(&'static str, bool);
    impl ProviderBase for Provider {
        fn name(&self) -> &str {
            self.0
        }
    }
    impl BrowserProvider for Provider {
        fn is_available(&self) -> bool {
            self.1
        }
        fn create_session(&self, _: &str) -> Result<SessionMetadata, SessionError> {
            panic!("registration must not activate a provider")
        }
        fn close_session(&self, _: &str) -> bool {
            false
        }
        fn emergency_cleanup(&self, _: &str) {}
    }
    #[test]
    fn explicit_unavailable_wins_and_unrelated_providers_are_not_automatic() {
        let home = Path::new("active");
        let mut registry = new_registry();
        registry
            .register(Arc::new(Provider("other", true)), None)
            .unwrap();
        assert!(resolve(&registry, home, None).is_none());
        registry
            .register(Arc::new(Provider("browserbase", true)), None)
            .unwrap();
        registry
            .register(Arc::new(Provider("browser-use", false)), None)
            .unwrap();
        assert_eq!(
            resolve(&registry, home, Some("browser-use"))
                .unwrap()
                .name(),
            "browser-use"
        );
        assert_eq!(
            resolve(&registry, home, Some("missing")).unwrap().name(),
            "browserbase"
        );
        assert!(resolve(&registry, home, Some("local")).is_none());
    }
}
