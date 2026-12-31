use super::base::{valid_name, Values};
use std::collections::{BTreeMap, BTreeSet};
pub fn alias_target<'a>(name: &'a str, profile: &str) -> Option<&'a str> {
    if profile.is_empty() {
        return None;
    }
    let suffix = format!("_{}", profile.to_ascii_uppercase().replace('-', "_"));
    let alias = name.strip_suffix(&suffix)?;
    (valid_name(alias)
        && ["_API_KEY", "_TOKEN", "_KEY", "_PASSWORD", "_SECRET"]
            .iter()
            .any(|tail| alias.ends_with(tail)))
    .then_some(alias)
}
#[derive(Default)]
pub struct Applied {
    pub owners: BTreeMap<String, String>,
    pub skipped: usize,
}
/// Sources are applied in caller-supplied priority order. A claimed name
/// cannot be stolen by another source's override flag.
pub fn apply_all(
    env: &mut Values,
    profile: &str,
    preserve: &BTreeSet<String>,
    bootstrap: &BTreeSet<String>,
    sources: &[(&str, &Values, bool)],
) -> Applied {
    let mut result = Applied::default();
    for &(source, values, overwrite) in sources {
        let mut expanded = values.clone();
        for (name, value) in values {
            if let Some(alias) = alias_target(name, profile) {
                expanded.insert(alias.into(), value.clone());
            }
        }
        for (name, value) in expanded {
            if !valid_name(&name)
                || value.is_empty()
                || value.contains('\0')
                || bootstrap.contains(&name)
                || result.owners.contains_key(&name)
                || env.contains_key(&name) && (!overwrite || preserve.contains(&name))
            {
                result.skipped += 1;
                continue;
            }
            env.insert(name.clone(), value);
            result.owners.insert(name, source.into());
        }
    }
    result
}

crate::hermes_cli::config::readers! {
    SecretsCfg {
        sources,
        preserve_existing,
        profile_alias => true,
    }
}

crate::native::records::record! {
    pub struct AppliedVar {
        name: String,
        source: String,
        shape: String,
        overrode_env: bool,
        authoritative: bool => false,
    }
}
