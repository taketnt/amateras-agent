use super::{
    base::{Principal, Source},
    registry::Registry,
    request_utils::extract_bearer,
};
use std::collections::BTreeSet;
#[derive(Default)]
pub struct TokenRoutes(BTreeSet<String>);
impl TokenRoutes {
    pub fn register(&mut self, path: &str) -> Result<(), u16> {
        if !path.starts_with("/api/")
            || path.contains(['?', '#', '{', '}'])
            || path.contains("//")
            || path.contains("..")
        {
            return Err(400);
        }
        self.0.insert(path.into());
        Ok(())
    }
    pub fn authenticate(
        &self,
        path: &str,
        auth: &str,
        registry: &Registry,
        name: &str,
    ) -> Result<Principal, u16> {
        if !self.0.contains(path) {
            return Err(403);
        }
        let p = registry.verify(name, extract_bearer(auth).ok_or(401u16)?)?;
        if p.source != Source::Bearer {
            return Err(403);
        }
        Ok(p)
    }
}
