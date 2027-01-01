//! Classify static import sites supplied by the local parser, without importing plugin code.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Api {
    pub packages: BTreeSet<String>,
    pub modules: BTreeSet<String>,
    pub public: BTreeSet<String>,
    pub local: BTreeSet<String>,
    pub aliases: BTreeMap<String, String>,
    pub private_methods: BTreeSet<String>,
    pub own_names: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub struct ImportSite {
    pub file: String,
    pub line: usize,
    pub module: String,
    pub name: String,
    pub type_checking: bool,
    pub relative: bool,
}

fn target(module: &str, name: &str) -> String {
    if name.is_empty() {
        module.into()
    } else {
        format!("{module}.{name}")
    }
}

impl Api {
    fn own(&self, path: &str) -> bool {
        !self.modules.contains(path)
            && path
                .match_indices('.')
                .any(|(pos, _)| self.local.contains(&path[pos + 1..]))
    }

    pub fn is_core(&self, module: &str, name: &str) -> bool {
        self.packages
            .contains(module.split('.').next().unwrap_or_default())
            && !self.local.contains(module)
            && !self.own(module)
            && !self.own(&target(module, name))
    }

    pub fn is_public_import(&self, module: &str, name: &str) -> bool {
        let path = target(module, name);
        let public = |m: &str| {
            self.public.contains(m) || self.aliases.get(m).is_some_and(|s| self.public.contains(s))
        };
        public(&path)
            || (!name.starts_with('_') && public(module))
            || self.public.contains(&format!("{module}:{name}"))
            || self.aliases.get(module).is_some_and(|m| {
                self.public.contains(&format!("{m}:{name}"))
                    || self.public.contains(&target(m, name))
            })
    }

    pub fn private_import_findings(&self, sites: &[ImportSite]) -> Vec<String> {
        let mut hits = BTreeSet::new();
        for site in sites {
            if site.relative
                || site.type_checking
                || !self.is_core(&site.module, &site.name)
                || self.is_public_import(&site.module, &site.name)
            {
                continue;
            }
            hits.insert(format!(
                "{} ({}:{})",
                target(&site.module, &site.name),
                site.file,
                site.line
            ));
        }
        hits.into_iter().collect()
    }

    pub fn private_attributes(&self, attributes: &[(String, usize, String)]) -> Vec<String> {
        attributes
            .iter()
            .filter(|(_, _, name)| {
                self.private_methods.contains(name) && !self.own_names.contains(name)
            })
            .map(|(file, line, name)| format!(".{name} ({file}:{line})"))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

crate::native::inputs::required! {
    Data {
        groups,
    }
    Group {
        entries,
    }
    Pyproject {
        tool,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_symbol_needs_explicit_export() {
        let mut api = Api::default();
        api.public.insert("gateway.api".into());
        assert!(api.is_public_import("gateway.api", "visible"));
        assert!(!api.is_public_import("gateway.api", "_private"));
        api.public.insert("gateway.api:_private".into());
        assert!(api.is_public_import("gateway.api", "_private"));
    }
}
