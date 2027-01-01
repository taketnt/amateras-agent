#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::{
    local_runtime::{
        catalog::{packaged_catalog, CatalogEntry},
        estimator::HardwareBudget,
    },
    web_routers::{_common::ProfileSettings, local_models::*},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    path::Path,
};
use support::{get, put, request, Unavailable};
const REPO: &str = "team/demo";
fn model() -> CatalogEntry {
    packaged_catalog().unwrap().remove(0)
}
fn demo() -> CatalogEntry {
    let mut e = model();
    e.id = "family".into();
    e.repo = REPO.into();
    e.min_engine.clear();
    e.variants.truncate(1);
    e.variants[0].files.truncate(1);
    let f = &mut e.variants[0].files[0];
    f.local = None;
    f.repo = None;
    f.path = "model.gguf".into();
    f.size_bytes = 4096;
    f.revision = "main".into();
    let mut asset = f.clone();
    asset.path = "companion.gguf".into();
    e.mmproj = Some(asset);
    e.draft = None;
    e.mtp_head = None;
    e
}

struct Controller {
    jobs: LocalJobs,
    workers: RefCell<Vec<(JobWorker, LocalPlan)>>,
    events: RefCell<Vec<String>>,
    entries: Vec<CatalogEntry>,
    inventory: Inventory,
    budget: HardwareBudget,
    managed: Cell<bool>,
    fail: Cell<bool>,
    installed: Cell<bool>,
    present: Cell<bool>,
    backend: Option<String>,
}
impl Controller {
    fn new() -> Self {
        Self {
            jobs: LocalJobs::default(),
            workers: RefCell::default(),
            events: RefCell::default(),
            entries: vec![demo()],
            inventory: Inventory {
                files: ["local.gguf".into()].into(),
                staged: ["local".into()].into(),
                ..Default::default()
            },
            budget: HardwareBudget {
                usable_vram_bytes: 128 << 30,
                total_device_bytes: 128 << 30,
                ..Default::default()
            },
            managed: Cell::default(),
            fail: Cell::default(),
            installed: Cell::default(),
            present: Cell::default(),
            backend: None,
        }
    }
    fn record(&self, s: String) -> Result<(), u16> {
        if self.fail.get() {
            return Err(503);
        }
        self.events.borrow_mut().push(s);
        Ok(())
    }
    fn pop(&self) -> (JobWorker, LocalPlan) {
        self.workers.borrow_mut().pop().unwrap()
    }
    fn ready(&mut self) {
        self.inventory.files.insert("model.gguf".into());
        self.inventory.assets.insert("companion.gguf".into());
        self.inventory.staged.insert("model".into());
    }
}
impl JobQueue for Controller {
    fn jobs(&self) -> &LocalJobs {
        &self.jobs
    }
    fn restart(&self, _: JobWorker) -> Result<(), u16> {
        Err(503)
    }
}
impl LocalControl for Controller {
    fn managed(&self) -> bool {
        self.managed.get()
    }
    fn catalog(&self) -> Result<CatalogView<'_>, u16> {
        Ok(CatalogView {
            entries: &self.entries,
            budget: &self.budget,
            backend: "metal",
            tag: "b999999",
            inventory: &self.inventory,
        })
    }
    fn runtime(&self, r: Option<&str>) -> Result<(String, String, bool), u16> {
        Ok((
            self.backend
                .clone()
                .unwrap_or_else(|| r.filter(|s| *s != "auto").unwrap_or("metal").into()),
            "b999999".into(),
            self.installed.get(),
        ))
    }
    fn enqueue(&self, w: JobWorker, plan: LocalPlan) -> Result<(), u16> {
        assert_eq!(self.jobs.get(w.id())?["status"], "running");
        self.record("queue".into())?;
        self.workers.borrow_mut().push((w, plan));
        Ok(())
    }
    fn server(&self, enabled: bool) -> Result<(), u16> {
        self.record(format!("server {enabled}"))
    }
    fn eject(&self, id: &str) -> Result<(), u16> {
        self.record(format!("eject {id}"))
    }
    fn remove(&self, r: Removal) -> Result<(), u16> {
        self.record(format!("remove {} {}", r.model_id, r.forget_sideload))
    }
    fn sideload(&self, path: &Path) -> Result<SideloadResult, u16> {
        if path != Path::new("/chosen/demo.gguf") {
            return Err(403);
        }
        self.record("import".into())?;
        Ok(SideloadResult {
            present: self.present.get(),
            companions: ["mmproj", "mtp_head", "private"].map(String::from).into(),
        })
    }
    fn allow_repository(&self, repo: &str) -> bool {
        repo == REPO
    }
}
fn host(p: &Controller) -> LocalActions<'_> {
    LocalActions {
        profiles: [("a".into(), p as &dyn LocalControl)].into(),
        default_profile: "a",
        writable: true,
    }
}
fn post(p: &Controller, path: &str, v: Value) -> Result<Value, u16> {
    request(&host(p), "POST", &format!("local-models/{path}"), None, v)
}
fn delete(p: &Controller, id: &str) -> Result<Value, u16> {
    request(
        &host(p),
        "DELETE",
        &format!("local-models/models/{id}"),
        None,
        Value::Null,
    )
}
fn setup(p: &Controller) -> Result<Value, u16> {
    post(p, "quickstart", json!({"model_id":"family"}))
}
fn download(p: &Controller) -> Result<Value, u16> {
    post(p, "download", json!({"model_id":"family"}))
}
fn row(p: &Controller) -> Value {
    p.jobs.list().unwrap()["jobs"][0].clone()
}

mod access {
    use super::*;
    #[test]
    fn read_only() {
        let p = Controller::new();
        let mut h = host(&p);
        h.writable = false;
        assert_eq!(
            request(
                &h,
                "POST",
                "local-models/server",
                None,
                json!({"action":"start"})
            ),
            Err(403)
        )
    }
    #[test]
    fn missing_profile() {
        let p = Controller::new();
        assert_eq!(
            request(
                &host(&p),
                "POST",
                "local-models/server",
                Some("b"),
                json!({"action":"start"})
            ),
            Err(404)
        )
    }
    #[test]
    fn cross_profile() {
        let p = Controller::new();
        assert_eq!(
            request(
                &host(&p),
                "POST",
                "local-models/server?profile=b",
                Some("a"),
                json!({"action":"stop"})
            ),
            Err(403)
        )
    }
    #[test]
    fn profile() {
        let p = Controller::new();
        assert!(request(
            &host(&p),
            "POST",
            "local-models/server",
            Some("a"),
            json!({"action":"stop"})
        )
        .is_ok())
    }
    #[test]
    fn unrelated() {
        let p = Controller::new();
        assert_eq!(put(&host(&p), "config", json!({"config":{}})), Err(403));
        assert_eq!(Unavailable(503).load(), Err(503))
    }
    #[test]
    fn status() {
        let p = Controller::new();
        assert_eq!(get(&host(&p), "local-models/status"), Err(403))
    }
    #[test]
    fn jobs() {
        let p = Controller::new();
        assert_eq!(get(&host(&p), "local-models/jobs"), Err(403))
    }
    #[test]
    fn pause() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "download/pause", json!({"job_id":"123"})),
            Err(403)
        )
    }
    #[test]
    fn resume() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "download/resume", json!({"job_id":"123"})),
            Err(403)
        )
    }
    #[test]
    fn runtime() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(post(&p, "runtime/install", json!({})), Err(409));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn transfer() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(post(&p, "download", json!({"model_id":"family"})), Err(409));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn quick() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(post(&p, "quickstart", json!({})), Err(409));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn activate() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(post(&p, "activate", json!({"model_id":"local"})), Err(409));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn import() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(
            post(&p, "sideload", json!({"path":"/chosen/demo.gguf"})),
            Err(409)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn browse() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(
            post(
                &p,
                "download-browsed",
                json!({"repo":"team/demo","paths":["a.gguf"]})
            ),
            Err(409)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn server() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(post(&p, "server", json!({"action":"start"})), Err(409));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn remove() {
        let p = Controller::new();
        p.managed.set(true);
        assert_eq!(delete(&p, "local"), Err(409))
    }
    #[test]
    fn eject() {
        let p = Controller::new();
        p.managed.set(true);
        assert!(post(&p, "eject", json!({"model_id":"local"})).is_ok())
    }
}

mod validation {
    use super::*;
    #[test]
    fn backend() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "runtime/install", json!({"backend":"nope"})),
            Err(400)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn bad_type() {
        let p = Controller::new();
        assert_eq!(post(&p, "runtime/install", json!({"backend":3})), Err(422));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn missing() {
        let p = Controller::new();
        assert_eq!(post(&p, "download", json!({})), Err(422));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn empty() {
        let p = Controller::new();
        assert_eq!(post(&p, "download", json!({"model_id":""})), Err(400));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn unknown() {
        let p = Controller::new();
        assert_eq!(post(&p, "download", json!({"model_id":"absent"})), Err(404));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn wrong() {
        let p = Controller::new();
        assert_eq!(post(&p, "quickstart", json!({"model_id":3})), Err(422));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn variant() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "quickstart", json!({"model_id":"model"})),
            Err(404)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn action() {
        let p = Controller::new();
        assert_eq!(post(&p, "server", json!({"action":"restart"})), Err(400));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn no_action() {
        let p = Controller::new();
        assert_eq!(post(&p, "server", json!({})), Err(422));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn blank() {
        let p = Controller::new();
        assert_eq!(post(&p, "eject", json!({"model_id":" "})), Err(400));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn slash() {
        let p = Controller::new();
        assert_eq!(post(&p, "eject", json!({"model_id":"../local"})), Err(400));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn not_staged() {
        let p = Controller::new();
        assert_eq!(post(&p, "activate", json!({"model_id":"model"})), Err(404));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn invalid() {
        let p = Controller::new();
        assert_eq!(post(&p, "activate", json!({"model_id":".."})), Err(400));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn relative() {
        let p = Controller::new();
        assert_eq!(post(&p, "sideload", json!({"path":"demo.gguf"})), Err(422));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn parent() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "sideload", json!({"path":"/a/../demo.gguf"})),
            Err(422)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn ext() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "sideload", json!({"path":"/chosen/demo.bin"})),
            Err(422)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn hidden() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "sideload", json!({"path":"/chosen/.gguf"})),
            Err(422)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn denied() {
        let p = Controller::new();
        assert_eq!(
            post(&p, "sideload", json!({"path":"/denied/demo.gguf"})),
            Err(403)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn no_file() {
        let p = Controller::new();
        assert_eq!(post(&p, "sideload", json!({})), Err(422));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn forbidden() {
        let p = Controller::new();
        assert_eq!(
            post(
                &p,
                "download-browsed",
                json!({"repo":"other/repo","paths":["a.gguf"]})
            ),
            Err(403)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn no_repo() {
        let p = Controller::new();
        assert_eq!(post(&p, "download-browsed", json!({"paths":[]})), Err(422));
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn paths() {
        let p = Controller::new();
        assert_eq!(
            post(
                &p,
                "download-browsed",
                json!({"repo":"team/demo","paths":[]})
            ),
            Err(422)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn invalid_paths() {
        let p = Controller::new();
        assert_eq!(
            post(
                &p,
                "download-browsed",
                json!({"repo":"team/demo","paths":"a.gguf"})
            ),
            Err(422)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn remote_parent() {
        let p = Controller::new();
        assert_eq!(
            post(
                &p,
                "download-browsed",
                json!({"repo":"team/demo","paths":["../a.gguf"]})
            ),
            Err(422)
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn split() {
        let p = Controller::new();
        assert_eq!(
            post(
                &p,
                "download-browsed",
                json!({"repo":"team/demo","paths":["a-00001-of-00002.gguf"]})
            ),
            Err(422)
        );
        assert!(p.events.borrow().is_empty())
    }
}

mod runtime {
    use super::*;
    #[test]
    fn auto() {
        let p = Controller::new();
        let r = post(&p, "runtime/install", json!({"backend":"auto"})).unwrap();
        assert_eq!(r["backend"], "metal");
        assert_eq!(r["tag"], "b999999");
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "runtime-install")
    }
    #[test]
    fn cuda() {
        let p = Controller::new();
        let r = post(&p, "runtime/install", json!({"backend":"cuda"})).unwrap();
        assert_eq!(r["backend"], "cuda");
        assert_eq!(r["tag"], "b999999");
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "runtime-install")
    }
    #[test]
    fn vulkan() {
        let p = Controller::new();
        let r = post(&p, "runtime/install", json!({"backend":"vulkan"})).unwrap();
        assert_eq!(r["backend"], "vulkan");
        assert_eq!(r["tag"], "b999999");
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "runtime-install")
    }
    #[test]
    fn metal() {
        let p = Controller::new();
        let r = post(&p, "runtime/install", json!({"backend":"metal"})).unwrap();
        assert_eq!(r["backend"], "metal");
        assert_eq!(r["tag"], "b999999");
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "runtime-install")
    }
    #[test]
    fn hip() {
        let p = Controller::new();
        let r = post(&p, "runtime/install", json!({"backend":"hip"})).unwrap();
        assert_eq!(r["backend"], "hip");
        assert_eq!(r["tag"], "b999999");
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "runtime-install")
    }
    #[test]
    fn cpu() {
        let p = Controller::new();
        let r = post(&p, "runtime/install", json!({"backend":"cpu"})).unwrap();
        assert_eq!(r["backend"], "cpu");
        assert_eq!(r["tag"], "b999999");
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "runtime-install")
    }
    #[test]
    fn default_backend() {
        let p = Controller::new();
        let r = post(&p, "runtime/install", json!({"backend":null})).unwrap();
        assert_eq!(r["backend"], "metal");
        assert_eq!(r["tag"], "b999999");
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "runtime-install")
    }
    #[test]
    fn typed() {
        let p = Controller::new();
        post(&p, "runtime/install", json!({})).unwrap();
        assert_eq!(
            p.pop().1,
            LocalPlan::Runtime {
                backend: "metal".into(),
                tag: "b999999".into()
            }
        )
    }
    #[test]
    fn start() {
        let p = Controller::new();
        let r = post(&p, "server", json!({"action":" Start "})).unwrap();
        assert_eq!(r, json!({"ok":true,"action":"start"}));
        assert_eq!(*p.events.borrow(), ["server true"]);
    }
    #[test]
    fn stop() {
        let p = Controller::new();
        post(&p, "server", json!({"action":"stop"})).unwrap();
        assert_eq!(*p.events.borrow(), ["server false"]);
    }
    #[test]
    fn eject() {
        let p = Controller::new();
        post(&p, "eject", json!({"model_id":"local"})).unwrap();
        assert_eq!(*p.events.borrow(), ["eject local"]);
    }
    #[test]
    fn remove() {
        let p = Controller::new();
        assert_eq!(delete(&p, "local"), Ok(json!({"ok":true})));
        assert_eq!(*p.events.borrow(), ["remove local true"]);
    }
    #[test]
    fn missing() {
        let p = Controller::new();
        assert_eq!(delete(&p, "absent"), Err(404))
    }
    #[test]
    fn activate() {
        let p = Controller::new();
        let r = post(&p, "activate", json!({"model_id":"local"})).unwrap();
        assert_eq!(r["job_id"], row(&p)["job_id"]);
        assert_eq!(row(&p)["kind"], "model-activate");
        assert_eq!(row(&p)["can_pause"], false);
        assert_eq!(
            p.pop().1,
            LocalPlan::Activate {
                model: "local".into()
            }
        )
    }
    #[test]
    fn sideload() {
        let p = Controller::new();
        let r = post(&p, "sideload", json!({"path":"/chosen/demo.gguf"})).unwrap();
        assert_eq!(
            r,
            json!({"ok":true,"model_id":"demo","companions":["mmproj","mtp_head"]})
        )
    }
    #[test]
    fn present() {
        let p = Controller::new();
        p.present.set(true);
        let r = post(&p, "sideload", json!({"path":"/chosen/demo.gguf"})).unwrap();
        assert_eq!(
            r,
            json!({"ok":true,"model_id":"demo","already_present":true})
        )
    }
    #[test]
    fn stop_error() {
        let p = Controller::new();
        p.fail.set(true);
        assert_eq!(post(&p, "server", json!({"action":"stop"})), Err(503))
    }
    #[test]
    fn eject_error() {
        let p = Controller::new();
        p.fail.set(true);
        assert_eq!(post(&p, "eject", json!({"model_id":"local"})), Err(503))
    }
    #[test]
    fn remove_error() {
        let p = Controller::new();
        p.fail.set(true);
        assert_eq!(delete(&p, "local"), Err(503))
    }
    #[test]
    fn import_error() {
        let p = Controller::new();
        p.fail.set(true);
        assert_eq!(
            post(&p, "sideload", json!({"path":"/chosen/demo.gguf"})),
            Err(503)
        )
    }
    #[test]
    fn transfer_error() {
        let p = Controller::new();
        p.fail.set(true);
        assert_eq!(download(&p), Err(503))
    }
}

mod transfers {
    use super::*;
    #[test]
    fn family() {
        let p = Controller::new();
        let r = download(&p).unwrap();
        assert_eq!(r["model_id"], "model");
        assert_eq!(row(&p)["model_id"], "family");
        assert_eq!(row(&p)["kind"], "model-download")
    }
    #[test]
    fn exact() {
        let p = Controller::new();
        let r = post(&p, "download", json!({"model_id":"model"})).unwrap();
        assert_eq!(r["model_id"], "model")
    }
    #[test]
    fn manifest() {
        let p = Controller::new();
        download(&p).unwrap();
        let LocalPlan::Download {
            model,
            files,
            browsed,
        } = p.pop().1
        else {
            panic!()
        };
        assert!(!browsed);
        assert_eq!(model, "model");
        assert_eq!(files.len(), 2);
        assert!(files[1].asset)
    }
    #[test]
    fn split_files() {
        let p = Controller::new();
        let r = post(
            &p,
            "download-browsed",
            json!({"repo":REPO,"paths":["sub/a-00001-of-00002.gguf","sub/a-00002-of-00002.gguf"]}),
        )
        .unwrap();
        assert_eq!(r["model_id"], "a");
        let LocalPlan::Download { files, browsed, .. } = p.pop().1 else {
            panic!()
        };
        assert!(browsed);
        assert_eq!(files.len(), 2)
    }
    #[test]
    fn skip() {
        let p = Controller::new();
        let r = post(
            &p,
            "download-browsed",
            json!({"repo":REPO,"paths":["local.gguf"]}),
        )
        .unwrap();
        assert_eq!(
            r,
            json!({"job_id":null,"already_downloaded":true,"model_id":"local"})
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn quick() {
        let p = Controller::new();
        let r = setup(&p).unwrap();
        assert_eq!(r["model_id"], "family");
        assert_eq!(r["needs_download"], true);
        assert_eq!(r["needs_runtime"], true);
        assert_eq!(r["download_bytes"], 8192);
        assert_eq!(row(&p)["kind"], "quickstart")
    }
    #[test]
    fn installed() {
        let p = Controller::new();
        p.installed.set(true);
        assert_eq!(setup(&p).unwrap()["needs_runtime"], false)
    }
    #[test]
    fn plan() {
        let p = Controller::new();
        setup(&p).unwrap();
        let LocalPlan::Setup {
            model,
            requested,
            backend,
            install,
            files,
        } = p.pop().1
        else {
            panic!()
        };
        assert_eq!(model, "model");
        assert_eq!(requested.as_deref(), Some("family"));
        assert_eq!(backend, "metal");
        assert!(install);
        assert_eq!(files.len(), 2)
    }
    #[test]
    fn exclusive() {
        let p = Controller::new();
        setup(&p).unwrap();
        assert_eq!(setup(&p), Err(409));
        assert_eq!(p.workers.borrow().len(), 1);
    }
    #[test]
    fn paused() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, _) = p.pop();
        w.step("downloading", "").unwrap();
        assert!(p.jobs.pause(w.id()).unwrap());
        assert!(w.checkpoint().is_err());
        assert_eq!(setup(&p), Err(409))
    }
    #[test]
    fn finished() {
        let p = Controller::new();
        setup(&p).unwrap();
        p.pop().0.finish("ready").unwrap();
        assert!(setup(&p).is_ok())
    }
    #[test]
    fn dispatch() {
        let p = Controller::new();
        p.fail.set(true);
        assert_eq!(setup(&p), Err(503));
        assert_eq!(row(&p)["status"], "error");
        p.fail.set(false);
        assert!(setup(&p).is_ok())
    }
    #[test]
    fn abandoned() {
        let p = Controller::new();
        setup(&p).unwrap();
        drop(p.pop());
        assert!(setup(&p).is_ok())
    }
    #[test]
    fn independent() {
        let p = Controller::new();
        download(&p).unwrap();
        assert!(setup(&p).is_ok())
    }
}

mod inventory {
    use super::*;
    #[test]
    fn already() {
        let mut p = Controller::new();
        p.ready();
        assert_eq!(
            download(&p),
            Ok(json!({"job_id":null,"already_downloaded":true,"model_id":"model"}))
        );
        assert!(p.events.borrow().is_empty())
    }
    #[test]
    fn partial() {
        let mut p = Controller::new();
        p.ready();
        p.inventory.assets.clear();
        assert!(download(&p).unwrap()["job_id"].is_string())
    }
    #[test]
    fn ready_setup() {
        let mut p = Controller::new();
        p.ready();
        let r = setup(&p).unwrap();
        assert_eq!(r["needs_download"], false);
        assert_eq!(r["download_bytes"], 0);
        assert!(r["job_id"].is_string())
    }
    #[test]
    fn remove() {
        let mut p = Controller::new();
        p.ready();
        delete(&p, "model").unwrap();
        assert_eq!(*p.events.borrow(), ["remove model false"]);
    }
    #[test]
    fn backend() {
        let mut p = Controller::new();
        p.backend = Some("custom".into());
        assert_eq!(setup(&p), Err(409))
    }
    #[test]
    fn mismatch() {
        let mut p = Controller::new();
        p.backend = Some("cpu".into());
        assert_eq!(
            post(&p, "runtime/install", json!({"backend":"metal"})),
            Err(409)
        )
    }
    #[test]
    fn no_candidates() {
        let mut p = Controller::new();
        p.entries.clear();
        assert_eq!(post(&p, "quickstart", json!({})), Err(409))
    }
    #[test]
    fn engine() {
        let mut p = Controller::new();
        p.entries[0].min_engine = "b1000000".into();
        assert_eq!(download(&p), Err(409))
    }
    #[test]
    fn capacity() {
        let mut p = Controller::new();
        p.budget = HardwareBudget::default();
        assert_eq!(setup(&p), Err(409))
    }
}

mod reselect {
    use super::*;
    #[test]
    fn phase() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        w.step("installing-runtime", "engine").unwrap();
        w.progress(8, 16, json!([[0, 8]])).unwrap();
        let next = w.after_install(&p, &plan).unwrap();
        assert!(matches!(next, LocalPlan::Setup { install: false, .. }));
        let r = row(&p);
        assert_eq!(r["job_id"], w.id());
        assert_eq!(r["done_bytes"], 0);
        assert_eq!(r["phase"], "downloading");
        assert!(r["total_bytes"].is_null());
        assert!(r.get("ranges").is_none());
        assert_eq!(r["detail"], "")
    }
    #[test]
    fn retry() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        w.after_install(&p, &plan).unwrap();
        w.progress(10, 20, json!([])).unwrap();
        assert_eq!(w.after_install(&p, &plan), Err(409));
        assert_eq!(row(&p)["done_bytes"], 10)
    }
    #[test]
    fn wrong_owner() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        let other = Controller::new();
        other.installed.set(true);
        assert_eq!(w.after_install(&other, &plan), Err(403))
    }
    #[test]
    fn managed() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        p.managed.set(true);
        assert_eq!(w.after_install(&p, &plan), Err(403))
    }
    #[test]
    fn pending() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        p.installed.set(false);
        assert_eq!(w.after_install(&p, &plan), Err(409))
    }
    #[test]
    fn paused() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        assert!(p.jobs.pause(w.id()).unwrap());
        assert_eq!(w.after_install(&p, &plan), Err(409));
        assert_eq!(row(&p)["status"], "paused")
    }
    #[test]
    fn completed() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        w.step("starting-server", "").unwrap();
        assert_eq!(w.after_install(&p, &plan), Err(409))
    }
    #[test]
    fn wrong_worker() {
        let p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        download(&p).unwrap();
        let (other, download_plan) = p.pop();
        assert_eq!(other.after_install(&p, &plan), Err(409));
        assert_eq!(w.after_install(&p, &download_plan), Err(409))
    }
}

mod reprobe {
    use super::*;
    #[test]
    fn no_space() {
        let mut p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        p.budget = HardwareBudget::default();
        assert_eq!(w.after_install(&p, &plan), Err(409))
    }
    #[test]
    fn ready() {
        let mut p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        p.ready();
        w.after_install(&p, &plan).unwrap();
        assert_eq!(row(&p)["phase"], "starting-server")
    }
    #[test]
    fn different() {
        let mut p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        p.entries[0].variants[0].files[0].path = "revised.gguf".into();
        let next = w.after_install(&p, &plan).unwrap();
        assert!(matches!(next,LocalPlan::Setup{model,..}if model=="revised"))
    }
    #[test]
    fn gone() {
        let mut p = Controller::new();
        setup(&p).unwrap();
        let (w, plan) = p.pop();
        p.installed.set(true);
        p.entries.clear();
        assert_eq!(w.after_install(&p, &plan), Err(404))
    }
}
#[test]
fn shared_runtime() {
    let a = Controller::new();
    let b = Controller::new();
    let h = LocalActions {
        profiles: [
            ("a".into(), &a as &dyn LocalControl),
            ("b".into(), &b as &dyn LocalControl),
        ]
        .into(),
        default_profile: "a",
        writable: true,
    };
    let start = |profile| {
        request(
            &h,
            "POST",
            "local-models/quickstart",
            Some(profile),
            json!({"model_id":"family"}),
        )
    };
    start("a").unwrap();
    assert_eq!(start("b"), Err(409));
    assert!(b.events.borrow().is_empty());
    a.pop().0.finish("done").unwrap();
    assert!(start("b").is_ok())
}
