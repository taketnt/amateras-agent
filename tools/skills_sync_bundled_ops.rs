use super::skills_hub_models::Files;
use std::collections::BTreeSet;
#[derive(Debug, PartialEq, Eq)]
pub struct Changes<'a> {
    pub added: BTreeSet<&'a str>,
    pub removed: BTreeSet<&'a str>,
    pub changed: BTreeSet<&'a str>,
}
pub fn diff<'a>(old: &'a Files, new: &'a Files) -> Changes<'a> {
    Changes {
        added: new
            .keys()
            .filter(|k| !old.contains_key(*k))
            .map(String::as_str)
            .collect(),
        removed: old
            .keys()
            .filter(|k| !new.contains_key(*k))
            .map(String::as_str)
            .collect(),
        changed: old
            .keys()
            .filter(|k| new.contains_key(*k) && old[*k] != new[*k])
            .map(String::as_str)
            .collect(),
    }
}
