//! Optional environment entry factories and lazy, reentrant publication.
use serde_json::{json, Map, Value};
use std::{
    cell::Cell,
    sync::{Arc, Mutex},
};

pub type Entries = Map<String, Value>;
type Fill = dyn Fn(&OptionalEnvVars) -> Result<Entries, String> + Send + Sync;
pub type Published = dyn Fn(&Entries) + Send + Sync;

thread_local! {
    static FILLING: Cell<bool> = const { Cell::new(false) };
}

struct Reset;

impl Drop for Reset {
    fn drop(&mut self) {
        FILLING.set(false);
    }
}

struct Pending {
    fill: Box<Fill>,
    published: Option<Arc<Published>>,
}

#[derive(Default)]
struct Table {
    entries: Entries,
    pending: Option<Arc<Pending>>,
}

#[derive(Default)]
pub struct OptionalEnvVars(Mutex<Table>);

impl OptionalEnvVars {
    /// Resolve deferred provider declarations before merging platform metadata.
    /// Never replace an existing core field, even on a differently cased match.
    pub fn register_platforms(&self, manifests: &[(&str, &Value)]) -> Result<usize, String> {
        self.ready()?;
        let incoming = super::config::manifest_env_info(manifests);
        let mut table = self.0.lock().map_err(|_| "env table unavailable")?;
        let mut names: std::collections::BTreeSet<_> = table
            .entries
            .keys()
            .map(|k| k.to_ascii_uppercase())
            .collect();
        let before = names.len();
        for (key, field) in incoming {
            if names.insert(key.clone()) {
                table.entries.insert(key, field);
            }
        }
        Ok(names.len() - before)
    }

    pub fn arm(
        &self,
        fill: impl Fn(&OptionalEnvVars) -> Result<Entries, String> + Send + Sync + 'static,
        published: Option<Arc<Published>>,
    ) {
        let pending = Pending {
            fill: Box::new(fill),
            published,
        };
        self.0.lock().unwrap_or_else(|e| e.into_inner()).pending = Some(Arc::new(pending));
    }

    pub fn insert(&self, key: String, value: Value) -> Option<Value> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .insert(key, value)
    }

    fn ready(&self) -> Result<(), String> {
        if FILLING.get() {
            return Ok(());
        }
        let pending = self
            .0
            .lock()
            .map_err(|_| "env table unavailable")?
            .pending
            .clone();
        let Some(pending) = pending else {
            return Ok(());
        };
        let entries = {
            FILLING.set(true);
            let _reset = Reset;
            (pending.fill)(self)?
        };
        {
            let mut table = self.0.lock().map_err(|_| "env table unavailable")?;
            if !table
                .pending
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &pending))
            {
                return Ok(());
            }
            table.entries.extend(entries.clone());
            table.pending = None;
        }
        if let Some(published) = &pending.published {
            published(&entries);
        }
        Ok(())
    }

    pub fn copy(&self) -> Result<Entries, String> {
        self.ready()?;
        Ok(self
            .0
            .lock()
            .map_err(|_| "env table unavailable")?
            .entries
            .clone())
    }

    pub fn get(&self, key: &str) -> Result<Option<Value>, String> {
        self.ready()?;
        Ok(self
            .0
            .lock()
            .map_err(|_| "env table unavailable")?
            .entries
            .get(key)
            .cloned())
    }

    pub fn contains_key(&self, key: &str) -> Result<bool, String> {
        self.ready()?;
        Ok(self
            .0
            .lock()
            .map_err(|_| "env table unavailable")?
            .entries
            .contains_key(key))
    }

    pub fn len(&self) -> Result<usize, String> {
        self.ready()?;
        Ok(self
            .0
            .lock()
            .map_err(|_| "env table unavailable")?
            .entries
            .len())
    }

    pub fn is_empty(&self) -> Result<bool, String> {
        Ok(self.len()? == 0)
    }
}

pub fn env(description: &str, prompt: &str, fields: Entries) -> Value {
    let mut entry = json!({"description":description, "prompt":prompt});
    if let Some(map) = entry.as_object_mut() {
        map.extend(fields);
    }
    entry
}

#[derive(Clone, Copy)]
pub struct Category {
    pub name: &'static str,
    pub password: bool,
    pub advanced: bool,
}

impl Category {
    pub const fn new(name: &'static str, password: bool, advanced: bool) -> Self {
        Self {
            name,
            password,
            advanced,
        }
    }

    pub fn make(&self, description: &str, prompt: &str, options: &Value) -> Value {
        let mut fields = Entries::new();
        for key in ["help", "url", "tools"] {
            if let Some(value) = options.get(key) {
                fields.insert(key.into(), value.clone());
            }
        }
        match options.get("password") {
            Some(Value::Null) => {}
            value => {
                let password = value.and_then(Value::as_bool).unwrap_or(self.password);
                fields.insert("password".into(), json!(password));
            }
        }
        fields.insert("category".into(), json!(self.name));
        if options["advanced"].as_bool().unwrap_or(self.advanced) {
            fields.insert("advanced".into(), json!(true));
        }
        env(description, prompt, fields)
    }
}

pub const PROV: Category = Category::new("provider", true, true);
pub const TOOL: Category = Category::new("tool", true, false);
pub const MSG: Category = Category::new("messaging", false, false);
pub const SKILL: Category = Category::new("skill", true, true);
pub const SETTING: Category = Category::new("setting", false, false);

pub fn base_url(name: &str, prompt_name: Option<&str>) -> Value {
    let display = prompt_name.filter(|s| !s.is_empty()).unwrap_or(name);
    PROV.make(
        &format!("{name} base URL override"),
        &format!("{display} base URL (leave empty for default)"),
        &json!({"url":null,"password":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn failed_fill_remains_armed_and_reentrant_reads_do_not_refill() {
        let table = OptionalEnvVars::default();
        let attempts = AtomicUsize::new(0);
        table.arm(
            move |vars| {
                assert_eq!(vars.len()?, 1);
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    return Err("retry".into());
                }
                let mut entries = Entries::new();
                entries.insert("SECOND".into(), base_url("Sample", None));
                Ok(entries)
            },
            None,
        );
        table.insert("FIRST".into(), json!({}));
        assert!(table.copy().is_err());
        assert_eq!(table.len().unwrap(), 2);
        let second = table.get("SECOND").unwrap().unwrap();
        assert_eq!(second["password"], false);
        assert_eq!(second.get("url"), Some(&Value::Null));
        assert!(TOOL
            .make("x", "y", &json!({"password":null}))
            .get("password")
            .is_none());
    }

    #[test]
    fn concurrent_readers_publish_once() {
        let table = OptionalEnvVars::default();
        let count = Arc::new(AtomicUsize::new(0));
        let observer = count.clone();
        table.arm(
            |_| Ok(Entries::new()),
            Some(Arc::new(move |_| {
                observer.fetch_add(1, Ordering::SeqCst);
            })),
        );
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| assert!(table.is_empty().unwrap()));
            }
        });
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
