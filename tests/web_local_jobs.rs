#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::web_routers::{_common::ProfileSettings, local_models::*};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Barrier, Mutex,
};
use support::{get, put, request, Unavailable};
#[derive(Default)]
struct Queue {
    jobs: LocalJobs,
    workers: Mutex<Vec<JobWorker>>,
    fail: AtomicBool,
}
impl JobQueue for Queue {
    fn jobs(&self) -> &LocalJobs {
        &self.jobs
    }
    fn restart(&self, w: JobWorker) -> Result<(), u16> {
        // The dispatch must not hold the registry lock through a callback.
        assert_eq!(self.jobs.get(w.id())?["status"], "running");
        if self.fail.load(Ordering::Relaxed) {
            return Err(503);
        }
        self.workers.lock().unwrap().push(w);
        Ok(())
    }
}
fn spec(resumable: bool) -> JobSpec {
    JobSpec {
        kind: "model-download".into(),
        target: "tiny".into(),
        model_id: Some("tiny".into()),
        resumable,
    }
}
fn host(q: &Queue) -> JobRoutes<'_> {
    JobRoutes {
        profiles: [("a".into(), q as &dyn JobQueue)].into(),
        default_profile: "a",
        writable: true,
    }
}
const JOBS: &str = "local-models/jobs";
const PAUSE: &str = "local-models/download/pause";
const RESUME: &str = "local-models/download/resume";
fn call(h: &JobRoutes<'_>, route: &str, id: &str) -> Result<Value, u16> {
    request(h, "POST", route, None, json!({"job_id":id}))
}
fn detail(h: &JobRoutes<'_>, id: &str) -> Value {
    get(h, &format!("{JOBS}/{id}")).unwrap()
}

mod routes {
    use super::*;
    #[test]
    fn list() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert_eq!(get(&h, JOBS).unwrap()["jobs"][0]["job_id"], id)
    }
    #[test]
    fn single() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert_eq!(detail(&h, &id)["target"], "tiny")
    }
    #[test]
    fn pause() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert_eq!(call(&h, PAUSE, &id), Ok(json!({"ok":true,"paused":true})))
    }
    #[test]
    fn repeat() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        call(&h, PAUSE, &id).unwrap();
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], false)
    }
    #[test]
    fn wait() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        call(&h, PAUSE, &id).unwrap();
        let r = detail(&h, &id);
        assert_eq!(r["pause_requested"], true);
        assert_eq!(r["can_pause"], false)
    }
    #[test]
    fn resume_running() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert_eq!(call(&h, RESUME, &id).unwrap()["resumed"], false)
    }
    #[test]
    fn resume_pending() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        call(&h, PAUSE, &id).unwrap();
        assert_eq!(call(&h, RESUME, &id).unwrap()["resumed"], false)
    }
    #[test]
    fn ready() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        call(&h, PAUSE, &id).unwrap();
        w.checkpoint().unwrap_err();
        assert_eq!(detail(&h, &id)["status"], "paused")
    }
    #[test]
    fn restart() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        call(&h, PAUSE, &id).unwrap();
        drop(w);
        assert_eq!(call(&h, RESUME, &id), Ok(json!({"ok":true,"resumed":true})));
        assert_eq!(q.workers.lock().unwrap()[0].attempt(), 2);
    }
    #[test]
    fn double_restart() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        call(&h, PAUSE, &id).unwrap();
        drop(w);
        call(&h, RESUME, &id).unwrap();
        assert_eq!(call(&h, RESUME, &id).unwrap()["resumed"], false);
        assert_eq!(q.workers.lock().unwrap().len(), 1);
    }
    #[test]
    fn failed_dispatch() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        q.fail.store(true, Ordering::Relaxed);
        call(&h, PAUSE, &id).unwrap();
        drop(w);
        assert_eq!(call(&h, RESUME, &id), Err(503));
        assert_eq!(detail(&h, &id)["status"], "error")
    }
    #[test]
    fn shared() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        let mut h = h;
        h.writable = false;
        assert_eq!(get(&h, JOBS).unwrap()["jobs"][0]["job_id"], id)
    }
    #[test]
    fn readonly() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        let mut h = h;
        h.writable = false;
        assert_eq!(call(&h, PAUSE, &id), Err(403));
        assert_eq!(call(&h, RESUME, &id), Err(403))
    }
    #[test]
    fn unknown_profile() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert_eq!(
            request(&h, "POST", PAUSE, Some("absent"), json!({"job_id":id})),
            Err(404)
        )
    }
    #[test]
    fn other_profile() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        let b = Queue::default();
        let mut h = h;
        h.profiles.insert("b".into(), &b);
        assert_eq!(
            request(&h, "POST", PAUSE, Some("b"), json!({"job_id":id})),
            Err(404)
        );
        assert_eq!(detail(&h, &id)["pause_requested"], false)
    }
    #[test]
    fn backup() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert_eq!(put(&h, "config", json!({"config":{}})), Err(403));
        assert_eq!(Unavailable(503).load(), Err(503));
        assert!(detail(&h, &id)["error"].is_null())
    }
    #[test]
    fn done() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.finish("ready").unwrap();
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], false);
        assert_eq!(call(&h, RESUME, &id).unwrap()["resumed"], false)
    }
    #[test]
    fn error() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.fail("failed").unwrap();
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], false);
        assert_eq!(call(&h, RESUME, &id).unwrap()["resumed"], false)
    }
    #[test]
    fn non_download() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("verifying-runtime", "").unwrap();
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], false);
        assert_eq!(call(&h, RESUME, &id).unwrap()["resumed"], false)
    }
    #[test]
    fn install() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("installing-runtime", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], true);
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], true)
    }
    #[test]
    fn engine() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("downloading-runtime", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], true);
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], true)
    }
    #[test]
    fn model() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("downloading", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], true);
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], true)
    }
    #[test]
    fn initial() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("starting", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], true);
        assert_eq!(call(&h, PAUSE, &id).unwrap()["paused"], true)
    }
    #[test]
    fn unpack() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("unpacking-runtime", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], false)
    }
    #[test]
    fn verify() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("verifying-runtime", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], false)
    }
    #[test]
    fn activating() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("starting-server", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], false)
    }
    #[test]
    fn setting() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("setting-default", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], false)
    }
    #[test]
    fn switching() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        w.step("restarting", "stage").unwrap();
        assert_eq!(detail(&h, &id)["can_pause"], false)
    }
    #[test]
    fn internal() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert!(detail(&h, &id).get("_stop_generation").is_none())
    }
    #[test]
    fn history() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert!(detail(&h, &id).get("samples").is_none())
    }
    #[test]
    fn worker() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert!(detail(&h, &id).get("attempt").is_none())
    }
    #[test]
    fn control() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert!(detail(&h, &id).get("pause").is_none())
    }
    #[test]
    fn callbacks() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(true)).unwrap();
        let id = w.id().to_owned();
        assert!(detail(&h, &id).get("resume").is_none())
    }
}

mod missing {
    use super::*;
    #[test]
    fn empty() {
        let q = Queue::default();
        let h = host(&q);
        assert_eq!(get(&h, JOBS), Ok(json!({"jobs":[]})))
    }
    #[test]
    fn single() {
        let q = Queue::default();
        let h = host(&q);
        assert_eq!(get(&h, "local-models/jobs/absent"), Err(404))
    }
    #[test]
    fn pause() {
        let q = Queue::default();
        let h = host(&q);
        assert_eq!(call(&h, PAUSE, "absent"), Err(404))
    }
    #[test]
    fn resume() {
        let q = Queue::default();
        let h = host(&q);
        assert_eq!(call(&h, RESUME, "absent"), Err(404))
    }
    #[test]
    fn invalid() {
        let q = Queue::default();
        let h = host(&q);
        assert_eq!(
            request(&h, "POST", PAUSE, None, json!({"job_id":3})),
            Err(422)
        )
    }
    #[test]
    fn missing_id() {
        let q = Queue::default();
        let h = host(&q);
        assert_eq!(request(&h, "POST", RESUME, None, json!({})), Err(422))
    }
    #[test]
    fn not_resumable() {
        let q = Queue::default();
        let h = host(&q);
        let w = q.jobs.start(spec(false)).unwrap();
        assert_eq!(call(&h, PAUSE, w.id()).unwrap()["paused"], false)
    }
    #[test]
    fn inactive() {
        let q = Queue::default();
        let h = host(&q);
        assert_eq!(get(&h, "local-models/hardware"), Err(403))
    }
}

mod history {
    use super::*;
    #[test]
    fn limit() {
        let q = Queue::default();
        let h = host(&q);
        let j = &q.jobs;
        let running = j.start_at(spec(true), 2.).unwrap();
        let parked = j.start_at(spec(true), 1.).unwrap();
        j.pause(parked.id()).unwrap();
        parked.checkpoint().unwrap_err();
        for i in 3..=30 {
            let w = j.start_at(spec(true), i as f64).unwrap();
            if i % 2 == 0 {
                w.finish("ok").unwrap()
            } else {
                w.fail("failed").unwrap()
            }
        }
        let r = get(&h, JOBS).unwrap();
        let rows = r["jobs"].as_array().unwrap();
        assert_eq!(rows[0]["job_id"], running.id());
        assert_eq!(rows.len(), 22)
    }
    #[test]
    fn paused() {
        let q = Queue::default();
        let h = host(&q);
        let j = &q.jobs;
        let running = j.start_at(spec(true), 2.).unwrap();
        let parked = j.start_at(spec(true), 1.).unwrap();
        j.pause(parked.id()).unwrap();
        parked.checkpoint().unwrap_err();
        for i in 3..=30 {
            let w = j.start_at(spec(true), i as f64).unwrap();
            if i % 2 == 0 {
                w.finish("ok").unwrap()
            } else {
                w.fail("failed").unwrap()
            }
        }
        let r = get(&h, JOBS).unwrap();
        let rows = r["jobs"].as_array().unwrap();
        assert_eq!(rows[0]["job_id"], running.id());
        assert_eq!(rows[1]["job_id"], parked.id())
    }
    #[test]
    fn newest() {
        let q = Queue::default();
        let h = host(&q);
        let j = &q.jobs;
        let running = j.start_at(spec(true), 2.).unwrap();
        let parked = j.start_at(spec(true), 1.).unwrap();
        j.pause(parked.id()).unwrap();
        parked.checkpoint().unwrap_err();
        for i in 3..=30 {
            let w = j.start_at(spec(true), i as f64).unwrap();
            if i % 2 == 0 {
                w.finish("ok").unwrap()
            } else {
                w.fail("failed").unwrap()
            }
        }
        let r = get(&h, JOBS).unwrap();
        let rows = r["jobs"].as_array().unwrap();
        assert_eq!(rows[0]["job_id"], running.id());
        assert_eq!(rows[2]["started_at"], 30.)
    }
    #[test]
    fn oldest() {
        let q = Queue::default();
        let h = host(&q);
        let j = &q.jobs;
        let running = j.start_at(spec(true), 2.).unwrap();
        let parked = j.start_at(spec(true), 1.).unwrap();
        j.pause(parked.id()).unwrap();
        parked.checkpoint().unwrap_err();
        for i in 3..=30 {
            let w = j.start_at(spec(true), i as f64).unwrap();
            if i % 2 == 0 {
                w.finish("ok").unwrap()
            } else {
                w.fail("failed").unwrap()
            }
        }
        let r = get(&h, JOBS).unwrap();
        let rows = r["jobs"].as_array().unwrap();
        assert_eq!(rows[0]["job_id"], running.id());
        assert_eq!(rows.last().unwrap()["started_at"], 11.)
    }
    #[test]
    fn mixed() {
        let q = Queue::default();
        let h = host(&q);
        let j = &q.jobs;
        let running = j.start_at(spec(true), 2.).unwrap();
        let parked = j.start_at(spec(true), 1.).unwrap();
        j.pause(parked.id()).unwrap();
        parked.checkpoint().unwrap_err();
        for i in 3..=30 {
            let w = j.start_at(spec(true), i as f64).unwrap();
            if i % 2 == 0 {
                w.finish("ok").unwrap()
            } else {
                w.fail("failed").unwrap()
            }
        }
        let r = get(&h, JOBS).unwrap();
        let rows = r["jobs"].as_array().unwrap();
        assert_eq!(rows[0]["job_id"], running.id());
        assert_eq!(rows[2]["status"], "done");
        assert_eq!(rows[3]["status"], "error")
    }
}

mod concurrent {
    use super::*;
    #[test]
    fn start() {
        let jobs = LocalJobs::default();
        let workers = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..12)
                .map(|_| scope.spawn(|| jobs.start(spec(true)).unwrap()))
                .collect();
            threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            jobs.list().unwrap()["jobs"].as_array().unwrap().len(),
            workers.len()
        )
    }
    #[test]
    fn pause() {
        let jobs = LocalJobs::default();
        let w = jobs.start(spec(true)).unwrap();
        let id = w.id();
        let sync = Arc::new(Barrier::new(8));
        let jobs = &jobs;
        let won = std::thread::scope(|scope| {
            let ts: Vec<_> = (0..8)
                .map(|_| {
                    let b = sync.clone();
                    scope.spawn(move || {
                        b.wait();
                        jobs.pause(id).unwrap()
                    })
                })
                .collect();
            ts.into_iter()
                .map(|t| t.join().unwrap())
                .filter(|&ok| ok)
                .count()
        });
        assert_eq!(won, 1)
    }
    #[test]
    fn resume() {
        let jobs = LocalJobs::default();
        let w = jobs.start(spec(true)).unwrap();
        let id = w.id();
        jobs.pause(id).unwrap();
        w.checkpoint().unwrap_err();
        let sync = Arc::new(Barrier::new(8));
        let jobs = &jobs;
        let won = std::thread::scope(|scope| {
            let ts: Vec<_> = (0..8)
                .map(|_| {
                    let b = sync.clone();
                    scope.spawn(move || {
                        b.wait();
                        jobs.resume(id).unwrap().is_some()
                    })
                })
                .collect();
            ts.into_iter()
                .map(|t| t.join().unwrap())
                .filter(|&ok| ok)
                .count()
        });
        assert_eq!(won, 1)
    }
}
