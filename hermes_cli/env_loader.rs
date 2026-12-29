//! Read-only dotenv layers. Every lookup is an explicit owner-scoped snapshot.
use super::{
    config_env_refs::Environment,
    config_env_routing::valid_name,
    config_secret_refs::is_sensitive_key,
    dotenv_parser::{decode_dotenv_bytes, parse_dotenv_bindings_text, resolve_dotenv_assignments},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

pub fn cleaned_credential(key: &str, value: &str) -> String {
    if ["_API_KEY", "_TOKEN", "_SECRET", "_KEY"]
        .iter()
        .any(|s| key.ends_with(*s))
    {
        value.chars().filter(char::is_ascii).collect()
    } else {
        value.to_owned()
    }
}

pub fn dotenv_text_for_load(raw: &[u8]) -> Result<String, String> {
    if raw.starts_with(&[255, 254, 0, 0]) || raw.starts_with(&[0, 0, 254, 255]) {
        return Err("unsupported dotenv encoding".into());
    }
    let utf16 = raw.starts_with(&[255, 254]) || raw.starts_with(&[254, 255]);
    if utf16 && raw.len() % 2 != 0 {
        return Err("truncated UTF-16 dotenv".into());
    }
    Ok(decode_dotenv_bytes(raw, true, true)
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

fn read(path: &Path) -> Result<String, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Ok(meta) if meta.is_file() && meta.len() <= 4 * 1024 * 1024 => {
            dotenv_text_for_load(&fs::read(path).map_err(|_| "cannot read dotenv")?)
        }
        _ => Err("unsafe or unreadable dotenv".into()),
    }
}

fn layer(
    text: &str,
    lookup: &Environment,
    allowed: &BTreeSet<String>,
    override_env: bool,
) -> Result<Environment, String> {
    let mut entries = Vec::new();
    let public: Environment = lookup
        .iter()
        .filter(|(k, _)| allowed.contains(*k) && !is_sensitive_key(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut secrets = Environment::new();
    for binding in parse_dotenv_bindings_text(text) {
        if binding.error {
            return Err("invalid dotenv assignment".into());
        }
        let Some((name, value)) = binding.assignment else {
            continue;
        };
        if !valid_name(&name) || !allowed.contains(&name) || name == "AMATERAS_HOME" {
            continue;
        }
        if is_sensitive_key(&name) {
            if let Some(raw) = value {
                if raw.contains("${") {
                    return Err("credential interpolation is disabled".into());
                }
                secrets.insert(name.clone(), cleaned_credential(&name, &raw));
            }
        } else {
            entries.push((name, value));
        }
    }
    let resolved = resolve_dotenv_assignments(&entries, &public, override_env, None, |_| false);
    let mut selected: Environment = resolved
        .into_iter()
        .filter_map(|(k, v)| v.map(|s| (k, s)))
        .collect();
    selected.extend(secrets);
    Ok(selected)
}

#[derive(Default)]
pub struct Layers {
    pub own: Environment,
    pub managed: Environment,
}

impl Layers {
    pub fn resolve(&self, key: &str) -> Option<&str> {
        self.managed
            .get(key)
            .or_else(|| self.own.get(key))
            .map(String::as_str)
    }

    pub fn has_nonblank_dotenv_value(&self, key: &str) -> bool {
        self.resolve(key).is_some_and(|v| !v.trim().is_empty())
    }

    pub fn env_provenance(&self) -> BTreeMap<&'static str, Vec<String>> {
        BTreeMap::from([
            ("dotenv", self.own.keys().cloned().collect()),
            ("managed", self.managed.keys().cloned().collect()),
        ])
    }
}

pub fn resolve_home_dotenv_layers(
    home: &Path,
    managed: Option<&Path>,
    lookup: &Environment,
    allowed: &BTreeSet<String>,
) -> Result<Layers, String> {
    let own = layer(&read(&home.join(".env"))?, lookup, allowed, true)?;
    let mut scope = lookup.clone();
    scope.extend(own.clone());
    let managed = match managed {
        Some(dir) => layer(&read(&dir.join(".env"))?, &scope, allowed, true)?,
        None => Environment::new(),
    };
    Ok(Layers { own, managed })
}

pub fn resolve_project_dotenv(
    path: &Path,
    lookup: &Environment,
    allowed: &BTreeSet<String>,
) -> Result<Environment, String> {
    let safe = allowed
        .iter()
        .filter(|k| !is_sensitive_key(k))
        .cloned()
        .collect();
    let mut result = layer(&read(path)?, lookup, &safe, false)?;
    result.retain(|key, _| !lookup.contains_key(key));
    Ok(result)
}

/// Return a staged edit for the authorized owner, preserving unrelated raw lines.
pub fn remove_whole_dotenv_assignments(raw: &str, key: &str) -> Result<Option<String>, String> {
    if !valid_name(key) {
        return Err("invalid environment name".into());
    }
    let mut out = String::new();
    let mut removed = false;
    for binding in parse_dotenv_bindings_text(raw) {
        if binding.error {
            return Err("invalid dotenv assignment".into());
        }
        if binding
            .assignment
            .as_ref()
            .is_some_and(|(name, _)| name == key)
        {
            removed = true;
        } else {
            out.push_str(binding.original);
        }
    }
    Ok(removed.then_some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_credential_expansion() {
        let allowed = BTreeSet::from(["LOCAL_TOKEN".into(), "NAME".into()]);
        let result = layer(
            "LOCAL_TOKEN=private\nNAME=${LOCAL_TOKEN}\n",
            &Environment::new(),
            &allowed,
            true,
        )
        .unwrap();
        assert_eq!(result["LOCAL_TOKEN"], "private");
        assert_ne!(result["NAME"], "private");
    }

    #[test]
    fn whole_assignment_removal() {
        let output = remove_whole_dotenv_assignments("A='one\ntwo'\nB=kept\nA=again\n", "A")
            .unwrap()
            .unwrap();
        assert_eq!(output.trim(), "B=kept");
    }
}
