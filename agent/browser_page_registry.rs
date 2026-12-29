use super::{browser_page_backend::BrowserPageBackend, provider_registry::ProviderRegistry};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::Arc,
};

pub type BrowserPageRegistry = ProviderRegistry<dyn BrowserPageBackend>;

pub fn new_registry() -> BrowserPageRegistry {
    ProviderRegistry::new(|key| key.trim().to_owned(), &[])
}

pub fn backend_for_task(
    registry: &BrowserPageRegistry,
    home: &Path,
    task_id: &str,
) -> Option<Arc<dyn BrowserPageBackend>> {
    registry.list_providers(home).into_iter().find(|provider| {
        matches!(
            catch_unwind(AssertUnwindSafe(|| provider.has_page(task_id))),
            Ok(Ok(true))
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::provider_base::ProviderBase;

    struct Page(&'static str, Result<bool, &'static str>);
    impl ProviderBase for Page {
        fn name(&self) -> &str {
            self.0
        }
    }
    impl BrowserPageBackend for Page {
        fn has_page(&self, _: &str) -> Result<bool, &'static str> {
            self.1
        }
    }

    #[test]
    fn lookup_is_ordered_scoped_and_skips_failure() {
        let home = Path::new("active");
        let mut registry = new_registry();
        registry
            .register(Arc::new(Page("b", Ok(true))), None)
            .unwrap();
        registry
            .register(Arc::new(Page("a", Ok(true))), None)
            .unwrap();
        registry
            .register(Arc::new(Page("a", Err("unavailable"))), Some(home))
            .unwrap();
        assert_eq!(
            backend_for_task(&registry, home, "task").unwrap().name(),
            "b"
        );
        assert_eq!(
            backend_for_task(&registry, Path::new("other"), "task")
                .unwrap()
                .name(),
            "a"
        );
    }
}
