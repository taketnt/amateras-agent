//! Expand references from a single owner-scoped configuration read.
use serde_json::Value;
use std::collections::BTreeMap;

pub type Environment = BTreeMap<String, String>;
pub type Snapshot = BTreeMap<String, Option<String>>;

pub fn process_env_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_uppercase()
    } else {
        name.to_owned()
    }
}

fn non_env_secret_ref(raw: &str) -> bool {
    let Some((source, _)) = raw.split_once(':') else {
        return false;
    };
    source
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_lowercase)
        && source
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

pub fn env_ref_var_name(raw: &str) -> Option<&str> {
    let body = raw.trim();
    if let Some(name) = body.strip_prefix("env:") {
        let name = name.trim();
        return (!name.is_empty()).then_some(name);
    }
    (!non_env_secret_ref(body) && !body.is_empty()).then_some(body)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Warning {
    MissingVariable(String),
    UnsupportedSource(String),
}

/// An explicit scope is authoritative. A missing profile secret never falls back
/// to another profile's process environment.
#[derive(Default, Clone, Copy)]
#[allow(clippy::type_complexity)]
pub struct EnvRefs<'a> {
    staged: Option<&'a Environment>,
    scope: Option<&'a Environment>,
    routed: Option<(&'a Environment, &'a dyn Fn(&str) -> bool)>,
}

impl<'a> EnvRefs<'a> {
    pub fn process() -> Self {
        Self::default()
    }

    pub fn refs_read_from(env: &'a Environment) -> Self {
        Self {
            staged: Some(env),
            ..Self::default()
        }
    }

    pub fn with_scope(mut self, scope: &'a Environment) -> Self {
        self.scope = Some(scope);
        self
    }

    pub fn with_routed_home(
        mut self,
        values: &'a Environment,
        is_global: &'a dyn Fn(&str) -> bool,
    ) -> Self {
        self.routed = Some((values, is_global));
        self
    }

    pub fn lookup(&self, name: &str) -> Option<String> {
        let key = process_env_key(name);
        if key.is_empty()
            || key.contains(['=', '\0'])
            || key.starts_with("HERMES_")
            || key.starts_with("_HERMES_")
        {
            return None;
        }
        if let Some(scope) = self.scope {
            return scope.get(&key).cloned();
        }
        if let Some((values, global)) = self.routed {
            if !global(&key) {
                return values.get(&key).cloned();
            }
        }
        match self.staged {
            Some(env) => env.get(&key).cloned(),
            None => std::env::var(key).ok(),
        }
    }

    pub fn env_snapshot_current(&self, snapshot: &Snapshot) -> bool {
        snapshot
            .iter()
            .all(|(key, old)| self.lookup(key).as_ref() == old.as_ref())
    }
}

fn expand_text(
    mut text: &str,
    env: &EnvRefs<'_>,
    snapshot: &mut Snapshot,
    warn: &mut impl FnMut(Warning),
) -> String {
    let mut out = String::new();
    while let Some((prefix, tail)) = text.split_once("${") {
        let Some((raw, rest)) = tail.split_once('}') else {
            break;
        };
        out.push_str(prefix);
        text = rest;
        let inner = raw.trim();
        if let Some(name) = env_ref_var_name(inner) {
            let value = snapshot
                .entry(name.to_owned())
                .or_insert_with(|| env.lookup(name));
            if let Some(value) = value {
                out.push_str(value);
                continue;
            }
            if inner.starts_with("env:") {
                warn(Warning::MissingVariable(name.into()));
            }
        } else if !inner.starts_with("env:") && non_env_secret_ref(inner) {
            warn(Warning::UnsupportedSource(
                inner.split(':').next().unwrap_or_default().into(),
            ));
        }
        out.push_str("${");
        out.push_str(raw);
        out.push('}');
    }
    out.push_str(text);
    out
}

pub fn expand_recorded(
    value: &Value,
    env: &EnvRefs<'_>,
    snapshot: &mut Snapshot,
    warn: &mut impl FnMut(Warning),
) -> Value {
    match value {
        Value::String(s) => Value::String(expand_text(s, env, snapshot, warn)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| expand_recorded(v, env, snapshot, warn))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), expand_recorded(v, env, snapshot, warn)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn expand_env_vars(value: &Value, env: &EnvRefs<'_>) -> Value {
    expand_recorded(value, env, &mut Snapshot::new(), &mut |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scope_misses_do_not_read_launch_values() {
        let launch = Environment::from([
            ("API_SERVER_KEY".into(), "launch".into()),
            ("PATH".into(), "global".into()),
            ("HERMES_HOME".into(), "ignored".into()),
        ]);
        let local = Environment::from([("NAME".into(), "${PATH}".into())]);
        let env = EnvRefs::refs_read_from(&launch).with_routed_home(&local, &|k| k == "PATH");
        let input =
            json!({"${PATH}":["${PATH}:${env: NAME}","${API_SERVER_KEY}","${HERMES_HOME}",4]});
        assert_eq!(
            expand_env_vars(&input, &env),
            json!({"${PATH}":["global:${PATH}","${API_SERVER_KEY}","${HERMES_HOME}",4]})
        );
        assert_eq!(env.with_scope(&local).lookup("PATH"), None);
    }

    #[test]
    fn unresolved_and_unterminated_references_stay_literal() {
        let values = Environment::new();
        let env = EnvRefs::refs_read_from(&values);
        let mut warnings = Vec::new();
        let mut snapshot = Snapshot::new();
        let raw = json!("${vault:item}${env:}${}${env:MISSING}${UNFINISHED");
        assert_eq!(
            expand_recorded(&raw, &env, &mut snapshot, &mut |w| warnings.push(w)),
            raw
        );
        assert_eq!(warnings.len(), 2);
        assert!(env.env_snapshot_current(&snapshot));
        let changed = Environment::from([("MISSING".into(), String::new())]);
        assert!(!EnvRefs::refs_read_from(&changed).env_snapshot_current(&snapshot));
    }
}
