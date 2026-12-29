//! Cache classifications only for the current result set. Reopen every file through Workspace.
use super::{guards::validate_relative, native::Workspace};
use std::{collections::BTreeMap, path::PathBuf};
pub struct ResultPaths<'a> {
    workspace: &'a Workspace,
    cache: BTreeMap<String, Option<PathBuf>>,
    allowed: &'a dyn Fn(&str) -> bool,
}
impl<'a> ResultPaths<'a> {
    pub fn new(workspace: &'a Workspace, allowed: &'a dyn Fn(&str) -> bool) -> Self {
        Self {
            workspace,
            cache: BTreeMap::new(),
            allowed,
        }
    }
    pub fn resolved(&mut self, path: &str) -> Option<&std::path::Path> {
        if !self.cache.contains_key(path) {
            let value = if validate_relative(path).is_ok()
                && (self.allowed)(path)
                && self.workspace.probe(path, false).ok().flatten().is_some()
            {
                Some(self.workspace.root().join(path))
            } else {
                None
            };
            self.cache.insert(path.into(), value);
        }
        self.cache.get(path)?.as_deref()
    }
    pub fn blocked(&mut self, path: &str) -> bool {
        self.resolved(path).is_none()
    }
}
