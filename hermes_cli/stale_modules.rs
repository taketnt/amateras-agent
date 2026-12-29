//! Compatibility cache for a caller upgrading an already loaded checkout.
use std::collections::{BTreeMap, BTreeSet};

const ROOT_CHECKS: &[(&str, &[&str])] = &[("utils", &["file_signature", "file_cache_version"])];

pub fn drop_stale_root_modules(
    modules: &mut BTreeMap<String, BTreeSet<String>>,
    required: Option<&[(&str, &[&str])]>,
) -> Vec<String> {
    let mut dropped = Vec::new();
    for &(name, attrs) in required.unwrap_or(ROOT_CHECKS) {
        if modules
            .get(name)
            .is_some_and(|symbols| attrs.iter().any(|attr| !symbols.contains(*attr)))
        {
            modules.remove(name);
            dropped.push(name.to_owned());
        }
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loaded_incomplete_modules_are_removed() {
        let mut cache = BTreeMap::from([
            ("utils".into(), BTreeSet::from(["file_signature".into()])),
            ("other".into(), BTreeSet::new()),
        ]);
        assert!(drop_stale_root_modules(&mut cache, Some(&[])).is_empty());
        assert_eq!(drop_stale_root_modules(&mut cache, None), ["utils"]);
        assert!(drop_stale_root_modules(&mut cache, None).is_empty());
        assert!(cache.contains_key("other"));
    }
}
