//! Per-profile suggestions. Only an explicit acceptance invokes job creation.
use super::jobs_time::{now_epoch, utc_iso};
use serde_json::{json, Value};
use std::{
    collections::hash_map::RandomState,
    fs::{self, OpenOptions},
    hash::BuildHasher,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const MAX_PENDING: usize = 5;
pub const VALID_SOURCES: &[&str] = &["catalog", "blueprint", "usage", "integration"];
static STORE: Mutex<()> = Mutex::new(());
static ACCEPT: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    On,
    Off,
    Unavailable,
}
pub fn suggestion_policy(config: Option<&Value>) -> Policy {
    let Some(cfg) = config else {
        return Policy::Unavailable;
    };
    let cron = &cfg["cron"];
    if cron.is_null() {
        return Policy::On;
    }
    if !cron.is_object() {
        return Policy::Unavailable;
    }
    let setting = &cron["proactive"];
    if setting.is_null() {
        return Policy::On;
    }
    match super::jobs_normalize::value_text(setting)
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "on" | "true" | "1" | "yes" => Policy::On,
        "off" | "false" | "0" | "no" => Policy::Off,
        _ => Policy::Unavailable,
    }
}

fn now() -> String {
    utc_iso(now_epoch())
}
fn id() -> String {
    // Opaque display IDs, never credentials.
    format!(
        "{:012x}",
        RandomState::new().hash_one(now()) & 0xffff_ffff_ffff
    )
}

pub struct Suggestion<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub source: &'a str,
    pub job_spec: Value,
    pub dedup_key: &'a str,
    pub requested: bool,
}

#[derive(Debug)]
pub enum AcceptError {
    Invalid(String),
    Registration(String),
    Storage(io::Error),
}
impl From<io::Error> for AcceptError {
    fn from(e: io::Error) -> Self {
        Self::Storage(e)
    }
}

pub struct SuggestionStore {
    path: PathBuf,
    pub policy: Policy,
}
fn pending(v: &Value) -> bool {
    v["status"] == "pending"
}
fn find(items: &[Value], key: &str) -> Option<usize> {
    if let Some(i) = items.iter().position(|v| v["id"] == key) {
        return Some(i);
    }
    if let Some(n) = key.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
        if let Some((pos, _)) = items.iter().enumerate().filter(|(_, v)| pending(v)).nth(n) {
            return Some(pos);
        }
    }
    let name = key.to_lowercase();
    items.iter().position(|v| {
        v["title"]
            .as_str()
            .is_some_and(|t| t.to_lowercase() == name)
    })
}

impl SuggestionStore {
    pub fn new(home: &Path, policy: Policy) -> Self {
        Self {
            path: home.join("cron/suggestions.json"),
            policy,
        }
    }

    pub fn load_suggestions(&self) -> Vec<Value> {
        let Ok(raw) = fs::read_to_string(&self.path) else {
            return vec![];
        };
        let Ok(mut data) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
            return vec![];
        };
        if data.is_object() {
            data = data["suggestions"].take()
        }
        if let Value::Array(rows) = data {
            rows
        } else {
            vec![]
        }
    }

    fn save(&self, items: &[Value]) -> io::Result<()> {
        let dir = self.path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let temp = dir.join(format!(".suggestions-{}.tmp", id()));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&temp)?;
        let result = (|| {
            let data = json!({"suggestions":items,"updated_at":now()});
            f.write_all(data.to_string().as_bytes())?;
            f.sync_all()?;
            drop(f);
            fs::rename(&temp, &self.path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }

    pub fn list_pending(&self) -> Vec<Value> {
        self.load_suggestions()
            .into_iter()
            .filter(pending)
            .collect()
    }

    pub fn add_suggestion(&self, s: Suggestion<'_>) -> io::Result<Option<Value>> {
        if !VALID_SOURCES.contains(&s.source)
            || s.title.trim().is_empty()
            || s.dedup_key.trim().is_empty()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid suggestion source, title or deduplication key",
            ));
        }
        if !s.requested && self.policy != Policy::On {
            return Ok(None);
        }
        let _guard = STORE.lock().unwrap();
        let mut entries = self.load_suggestions();
        if entries.iter().filter(|v| pending(v)).count() >= MAX_PENDING
            || entries.iter().any(|v| {
                v["dedup_key"] == s.dedup_key.trim()
                    && matches!(
                        v["status"].as_str(),
                        Some("dismissed" | "accepted" | "pending")
                    )
            })
        {
            return Ok(None);
        }
        let record = json!({"id":id(),"title":s.title.trim(),"description":s.description.trim(),"source":s.source,
            "job_spec":s.job_spec,"dedup_key":s.dedup_key.trim(),"status":"pending","created_at":now()});
        entries.push(record.clone());
        self.save(&entries)?;
        Ok(Some(record))
    }

    pub fn record_answer(
        &self,
        title: &str,
        description: &str,
        source: &str,
        key: &str,
        accepted: bool,
    ) -> io::Result<()> {
        let _guard = STORE.lock().unwrap();
        let mut entries = self.load_suggestions();
        entries.retain(|v| v["dedup_key"] != key);
        let stamp = now();
        entries.push(
            json!({"id":id(),"title":title.trim(),"description":description.trim(),"source":source,
            "job_spec":{},"dedup_key":key,"status":if accepted{"accepted"}else{"dismissed"},
            "created_at":stamp,"resolved_at":stamp}),
        );
        self.save(&entries)
    }

    pub fn get_suggestion(&self, key: &str) -> Option<Value> {
        let rows = self.load_suggestions();
        find(&rows, key).map(|i| rows[i].clone())
    }

    fn set_status(&self, key: &str, status: &str) -> io::Result<bool> {
        let _guard = STORE.lock().unwrap();
        let mut rows = self.load_suggestions();
        let Some(i) = find(&rows, key) else {
            return Ok(false);
        };
        rows[i]["status"] = status.into();
        rows[i]["resolved_at"] = now().into();
        self.save(&rows)?;
        Ok(true)
    }

    pub fn dismiss_suggestion(&self, key: &str) -> io::Result<bool> {
        self.set_status(key, "dismissed")
    }

    /// Registration errors occur after creation. Mark the record accepted
    /// even then, to prevent a retry from creating a second job.
    pub fn accept_suggestion(
        &self,
        key: &str,
        origin: Option<&Value>,
        create: impl FnOnce(Value) -> Result<Value, AcceptError>,
    ) -> Result<Option<Value>, AcceptError> {
        let _guard = ACCEPT.lock().unwrap();
        let Some(record) = self.get_suggestion(key).filter(pending) else {
            return Ok(None);
        };
        let id = record["id"]
            .as_str()
            .ok_or_else(|| AcceptError::Invalid("missing suggestion ID".into()))?;
        let mut spec = record["job_spec"].clone();
        if !spec.is_object() {
            return Err(AcceptError::Invalid("invalid job spec".into()));
        }
        if let Some(origin) = origin.filter(|_| spec.get("origin").is_none()) {
            spec["origin"] = origin.clone();
        }
        let job = create(spec);
        if matches!(&job, Ok(_) | Err(AcceptError::Registration(_))) {
            self.set_status(id, "accepted")?;
        }
        job.map(Some)
    }

    pub fn clear_resolved(&self) -> io::Result<usize> {
        let _guard = STORE.lock().unwrap();
        let mut rows = self.load_suggestions();
        let count = rows.len();
        rows.retain(|r| r["status"] != "accepted");
        let removed = count - rows.len();
        if removed > 0 {
            self.save(&rows)?;
        }
        Ok(removed)
    }
}

crate::hermes_cli::config::readers! {
    Config {
        cron,
    }
    CronCfg {
        proactive,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        suggestions,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Spec {
        origin ["origin"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        cron,
    }
    CronCfg {
        proactive,
    }
    Existing {
        dedup_key,
    }
}

crate::native::inputs::assign! {
    Spec {
        set_origin ["origin"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_dedup_and_registration_retry() {
        let dir = std::env::temp_dir().join(format!("amateras-suggestion-{}", id()));
        let store = SuggestionStore::new(&dir, Policy::Off);
        let add = |key, requested| {
            store
                .add_suggestion(Suggestion {
                    title: "Test",
                    description: "",
                    source: "catalog",
                    job_spec: json!({}),
                    dedup_key: key,
                    requested,
                })
                .unwrap()
        };
        assert!(add("a", false).is_none());
        assert!(add("a", true).is_some());
        assert!(add("a", true).is_none());
        assert!(store.dismiss_suggestion("1").unwrap());
        assert!(add("a", true).is_none());
        let record = add("b", true).unwrap();
        assert!(store
            .accept_suggestion("1", None, |_| Err(AcceptError::Registration(
                "failed".into()
            )))
            .is_err());
        assert!(store
            .accept_suggestion(record["id"].as_str().unwrap(), None, |_| panic!())
            .unwrap()
            .is_none());
        assert_eq!(store.clear_resolved().unwrap(), 1);
        assert_eq!(store.load_suggestions().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
