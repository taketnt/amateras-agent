//! Profile-scoped overlays for a child process. No process environment is mutated.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Arc, Mutex, OnceLock, Weak},
};

pub type Resolver = Arc<dyn Fn(&str) -> Result<Value, String> + Send + Sync>;
pub type Overlay = BTreeMap<String, Option<String>>;

struct Registration {
    scope: String,
    owner: Option<String>,
    names: BTreeSet<String>,
    resolver: Resolver,
}

#[derive(Default)]
struct State {
    live: Vec<Arc<Registration>>,
    declared: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Default, Clone)]
pub struct SessionEnv(Arc<Mutex<State>>);

pub fn registry() -> &'static SessionEnv {
    static INSTANCE: OnceLock<SessionEnv> = OnceLock::new();
    INSTANCE.get_or_init(SessionEnv::default)
}

pub struct Release {
    state: Weak<Mutex<State>>,
    entry: Weak<Registration>,
}

impl Release {
    pub fn release(&self) {
        if let (Some(state), Some(entry)) = (self.state.upgrade(), self.entry.upgrade()) {
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .live
                .retain(|item| !Arc::ptr_eq(item, &entry));
        }
    }
}

fn env_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name.to_string()
    }
}

fn valid(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    (1..=128).contains(&name.len())
        && !upper.starts_with("AMATERAS_")
        && !upper.starts_with("HERMES_")
        && name
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
}

impl SessionEnv {
    pub fn register_session_env<'a>(
        &self,
        scope: &str,
        names: impl IntoIterator<Item = &'a str>,
        resolver: Resolver,
        owner: Option<&str>,
    ) -> Result<Release, String> {
        let names: BTreeSet<_> = names.into_iter().map(env_key).collect();
        if names.is_empty() || names.iter().any(|n| !valid(n)) {
            return Err("invalid or reserved session environment variable".into());
        }
        let mut state = self.0.lock().map_err(|_| "registry unavailable")?;
        for reg in &state.live {
            if reg.scope == scope && reg.owner.as_deref() != owner {
                if let Some(key) = names.intersection(&reg.names).next() {
                    let holder = reg.owner.as_deref().unwrap_or("another plugin");
                    return Err(format!(
                        "session env '{key}' already registered by '{holder}'"
                    ));
                }
            }
        }
        state
            .declared
            .entry(scope.to_owned())
            .or_default()
            .extend(names.iter().cloned());
        let entry = Arc::new(Registration {
            scope: scope.to_owned(),
            owner: owner.map(str::to_string),
            names,
            resolver,
        });
        let release = Release {
            state: Arc::downgrade(&self.0),
            entry: Arc::downgrade(&entry),
        };
        state.live.push(entry);
        Ok(release)
    }

    pub fn session_env_names(&self, scope: &str) -> BTreeSet<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .declared
            .get(scope)
            .cloned()
            .unwrap_or_default()
    }

    pub fn resolve_session_env(&self, scope: &str, session_id: &str) -> Overlay {
        let mut overlay = Overlay::new();
        if session_id.is_empty() {
            return overlay;
        }
        let entries = match self.0.lock() {
            Ok(state) => state.live.clone(),
            Err(_) => return overlay,
        };
        for reg in entries.iter().filter(|r| r.scope == scope) {
            let Ok(Ok(Value::Object(values))) =
                catch_unwind(AssertUnwindSafe(|| (reg.resolver)(session_id)))
            else {
                continue;
            };
            for (name, value) in values {
                let name = env_key(&name);
                if reg.names.contains(&name) {
                    match value {
                        Value::String(s) => {
                            overlay.insert(name, Some(s));
                        }
                        Value::Null => {
                            overlay.insert(name, None);
                        }
                        _ => {}
                    }
                }
            }
        }
        overlay
    }

    pub fn exclude_from_snapshot(&self, scope: &str, snapshot: &mut BTreeMap<String, String>) {
        let excluded = self.session_env_names(scope);
        snapshot.retain(|key, _| !excluded.contains(&env_key(key)));
    }
}

crate::native::patterns::compiled!(NAME_PATTERN, r#"\A(?:[A-Za-z_][A-Za-z0-9_]{0,127})\z"#);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn isolate_profiles_and_keep_exclusions_after_release() {
        let env = SessionEnv::default();
        let read: Resolver = Arc::new(|id| Ok(json!({"PANE":id, "UNDECLARED":"ignored"})));
        let first = env
            .register_session_env("a", ["PANE"], read.clone(), Some("one"))
            .unwrap();
        assert!(env
            .register_session_env("a", ["PANE"], read.clone(), Some("two"))
            .is_err());
        let other = env
            .register_session_env("b", ["PANE"], read, Some("two"))
            .unwrap();
        let unset = env
            .register_session_env(
                "a",
                ["PANE"],
                Arc::new(|_| Ok(json!({"PANE":null}))),
                Some("one"),
            )
            .unwrap();
        assert_eq!(env.resolve_session_env("a", "x")["PANE"], None);
        assert_eq!(
            env.resolve_session_env("b", "y")["PANE"].as_deref(),
            Some("y")
        );
        unset.release();
        unset.release();
        let values = env.resolve_session_env("a", "z");
        assert_eq!(values.len(), 1);
        assert_eq!(values["PANE"].as_deref(), Some("z"));
        first.release();
        other.release();
        assert!(env.resolve_session_env("a", "x").is_empty());
        let mut snapshot = BTreeMap::from([("PANE".into(), "old".into())]);
        env.exclude_from_snapshot("unrelated", &mut snapshot);
        assert_eq!(snapshot.len(), 1);
        env.exclude_from_snapshot("a", &mut snapshot);
        assert!(snapshot.is_empty());
    }

    #[test]
    fn names_and_faulty_resolvers() {
        for invalid in ["", "2x", "X-Y", "amateras_home", "É", &"X".repeat(129)] {
            assert!(!valid(invalid));
        }
        assert!(valid(&"X".repeat(128)));
        assert_eq!(env_key("pane"), if cfg!(windows) { "PANE" } else { "pane" });
        let env = SessionEnv::default();
        for result in [Err("failed".into()), Ok(json!(2)), Ok(json!({"K":3}))] {
            env.register_session_env("p", ["K"], Arc::new(move |_| result.clone()), None)
                .unwrap();
        }
        assert!(env.resolve_session_env("p", "x").is_empty());
        assert!(env.resolve_session_env("p", "").is_empty());
    }
}
