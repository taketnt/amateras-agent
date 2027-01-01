use amateras_agent::cron::jobs::CronStore;
use amateras_agent::{
    cron::job_args::{EndpointPolicy, Origin},
    hermes_cli::web_server_cron::DashboardPolicy,
};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
pub struct Root {
    pub home: PathBuf,
    pub store: CronStore,
}
impl Root {
    pub fn new(rows: Value) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let home = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tmp")
            .join(format!(
                "{}-{}-{}-{}",
                env!("CARGO_CRATE_NAME"),
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&home).unwrap();
        let store = CronStore::open(&home).unwrap();
        let r = Self { home, store };
        r.write(json!({"jobs":rows}).to_string());
        r
    }
    pub fn write(&self, data: String) {
        fs::write(self.home.join("cron/jobs.json"), data).unwrap()
    }

    pub fn empty() -> Self {
        Self::new(json!([]))
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.home).unwrap()
    }
}
#[derive(Default)]
pub struct Policy {
    pub changes: RefCell<Vec<String>>,
    pub forced: Cell<Option<bool>>,
    pub accepted: Cell<Option<bool>>,
}
impl EndpointPolicy for Policy {
    fn origin(&self, s: &str) -> Option<Origin> {
        Some(Origin {
            scheme: "https".into(),
            host: s.strip_prefix("https://")?.split('/').next()?.into(),
            port: None,
            loopback: false,
        })
    }
    fn configured_endpoints(&self, p: &str) -> Option<Vec<String>> {
        (p == "safe").then(|| vec!["https://safe.test".into()])
    }
    fn custom_uses_stored_key(&self, _: &str) -> bool {
        true
    }
}
impl DashboardPolicy for Policy {
    type Endpoints = Self;
    fn endpoints(&self, _: &str) -> &Self {
        self
    }
    fn delivery_profile(&self, owner: &str, target: &str) -> Option<bool> {
        Some(owner == target)
    }
    fn model_pin(&self, owner: &str) -> Option<(String, String)> {
        (owner == "default").then(|| ("safe".into(), "main".into()))
    }
    fn changed(&self, owner: &str) {
        self.changes.borrow_mut().push(owner.into())
    }
    fn fire(&self, _: &str, _: &Value, force: bool) -> Result<bool, u16> {
        self.forced.set(Some(force));
        self.accepted.get().ok_or(503)
    }
}
