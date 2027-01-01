mod temp;
use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    import_record::{Journal, Processes},
    web_routers::transfer::*,
    web_server_app::{App, Request},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use temp::Temp;
struct System;
impl Processes for System {
    fn start_time(&self, _: u32) -> Option<i64> {
        Some(42)
    }
    fn exists(&self, _: u32) -> bool {
        true
    }
}
pub struct Machine {
    pub workers: RefCell<Vec<ImportWorker>>,
    pub store: Backups,
    pub root: PathBuf,
    pub runs: Transfers,
    pub journal: Journal,
    pub configured: Cell<bool>,
    pub accept: Cell<bool>,
    pub zip: Cell<bool>,
    pub writable: Cell<bool>,
    pub packing: Cell<u8>,
    pub remove: Cell<bool>,
    pub profiles: Cell<bool>,
    pub owner: Cell<bool>,
    pub scoped: Cell<bool>,
    pub _dir: Temp,
}
impl Machine {
    pub fn new() -> Self {
        let t = Temp::new();
        let journal = Journal::new(t.0.clone(), Arc::new(System));
        let root = t.0.join("profiles");
        fs::create_dir(&root).unwrap();
        Self {
            workers: RefCell::default(),
            store: Backups::new(&t.0.join("backups")).unwrap(),
            root,
            runs: Transfers::new(journal.clone()),
            journal,
            configured: Cell::new(true),
            accept: Cell::new(true),
            zip: Cell::new(true),
            writable: Cell::new(true),
            packing: Cell::new(0),
            remove: Cell::new(true),
            profiles: Cell::default(),
            owner: Cell::new(true),
            scoped: Cell::default(),
            _dir: t,
        }
    }
    pub fn raw(
        &self,
        method: &str,
        path: &str,
        data: &[u8],
        length: Option<&str>,
    ) -> Result<Value, u16> {
        let mut h = TransferRoutes {
            profiles: [("default".into(), self as &dyn TransferHost)].into(),
            default_profile: "default",
            writable: self.writable.get(),
            runs: &self.runs,
        };
        if self.profiles.get() {
            h.profiles.insert("work".into(), self);
        }
        let p = Principal {
            user: "owner".into(),
            provider: "local".into(),
            source: Source::Session,
            local_owner: self.owner.get(),
            profile: self.scoped.get().then(|| "default".into()),
        };
        let origin = "https://app.example";
        App::new(origin, "", BODY_MAX * 2, "webapp")
            .unwrap()
            .dispatch(
                Request {
                    method,
                    target: &format!("/api/ops/{path}"),
                    host: "app.example",
                    origin: Some(origin),
                    length,
                    content_type: Some("application/json"),
                    principal: Some(&p),
                },
                data,
                &h,
            )
    }
    pub fn post(&self, path: &str, v: Value) -> Result<Value, u16> {
        self.raw(
            "POST",
            &format!("transfer/{path}"),
            v.to_string().as_bytes(),
            None,
        )
    }
    pub fn get(&self, path: &str) -> Result<Value, u16> {
        self.raw("GET", path, &[], None)
    }
    pub fn upload(&self) -> String {
        self.post("chunk", json!({"offset":0,"data":"YWJj"}))
            .unwrap()["upload_id"]
            .as_str()
            .unwrap()
            .into()
    }
    pub fn pop(&self) -> ImportWorker {
        self.workers.borrow_mut().pop().unwrap()
    }
    pub fn input(&self) -> Value {
        json!({"upload_id":self.upload(),"size":3,"profiles":[{"archive_root":"default","name":"One"}],"request_key":"test-run"})
    }
}
impl TransferHost for Machine {
    fn backups(&self) -> &Backups {
        &self.store
    }
    fn profiles_root(&self) -> &Path {
        &self.root
    }
    fn configured(&self) -> bool {
        self.configured.get()
    }
    fn hostname(&self) -> &str {
        "Sample.local"
    }
    fn pack(&self, names: &[String], out: &mut File) -> Result<Vec<Packed>, u16> {
        let mode = self.packing.get();
        if mode != 1 {
            out.write_all(b"abc").unwrap()
        }
        if mode == 2 {
            return Err(503);
        }
        if mode == 3 {
            return Ok(vec![]);
        }
        Ok(names
            .iter()
            .map(|s| Packed {
                name: if mode == 4 { "wrong".into() } else { s.clone() },
                display_name: s.to_uppercase(),
                sign_ins: vec!["sample".into()],
            })
            .collect())
    }
    fn valid_zip(&self, path: &Path) -> Result<bool, u16> {
        assert_eq!(fs::read(path).unwrap(), b"abc");
        Ok(self.zip.get())
    }
    fn enqueue(&self, worker: ImportWorker) -> Result<(), u16> {
        if !self.accept.get() {
            return Err(503);
        }
        assert_eq!(
            self.journal
                .running()
                .unwrap()
                .unwrap()
                .action_id
                .as_deref(),
            Some(worker.id())
        );
        self.workers.borrow_mut().push(worker);
        Ok(())
    }
    fn remove_owned(&self, id: &str, entry: &Value) -> Result<(), u16> {
        let dir = self.root.join(entry["name"].as_str().unwrap());
        if !self.remove.get()
            || !amateras_agent::hermes_cli::profile_transfer_receive::created_by(&dir, id, entry)
        {
            return Err(403);
        }
        fs::remove_dir_all(dir).map_err(|_| 503)
    }
}
