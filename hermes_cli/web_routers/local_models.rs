use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/local-models/status", "local_models_status")
        .router("local_models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/local-models/hardware", "local_models_hardware")
        .router("local_models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/local-models/catalog", "local_models_catalog")
        .router("local_models")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/runtime/install",
        "local_models_runtime_install",
    )
    .router("local_models")
    .body("RuntimeInstallBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/download",
        "local_models_download",
    )
    .router("local_models")
    .body("ModelDownloadBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/download/pause",
        "local_models_download_pause",
    )
    .router("local_models")
    .body("JobIdBody", true),
    Route::new(
        "POST",
        "/api/local-models/download/resume",
        "local_models_download_resume",
    )
    .router("local_models")
    .body("JobIdBody", true),
    Route::new(
        "DELETE",
        "/api/local-models/models/{model_id}",
        "local_models_delete",
    )
    .router("local_models")
    .params(&[Param::new("model_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/local-models/quickstart",
        "local_models_quickstart",
    )
    .router("local_models")
    .body("QuickstartBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/local-models/server", "local_models_server")
        .router("local_models")
        .body("ServerActionBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/local-models/eject", "local_models_eject")
        .router("local_models")
        .body("ModelEjectBody", true),
    Route::new(
        "POST",
        "/api/local-models/activate",
        "local_models_activate",
    )
    .router("local_models")
    .body("ModelActivateBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/local-models/jobs", "local_models_jobs").router("local_models"),
    Route::new("GET", "/api/local-models/jobs/{job_id}", "local_models_job")
        .router("local_models")
        .params(&[Param::new("job_id", Kind::Str, true)]),
    Route::new("GET", "/api/local-models/search", "local_models_search")
        .router("local_models")
        .params(&[
            Param::new("q", Kind::Str, true),
            Param::new("limit", Kind::Int, false).fallback("20"),
        ]),
    Route::new(
        "GET",
        "/api/local-models/search/files",
        "local_models_search_files",
    )
    .router("local_models")
    .params(&[Param::new("repo", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/local-models/download-browsed",
        "local_models_download_browsed",
    )
    .router("local_models")
    .body("BrowsedDownloadBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/local-models/sideload",
        "local_models_sideload",
    )
    .router("local_models")
    .body("SideloadBody", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
];

crate::hermes_cli::config::readers! {
    Config {
        local_runtime,
        local_runtime_enabled ["local_runtime", "enabled"],
    }
}

pub fn matches_download_phases(value: &str) -> bool {
    matches!(
        value,
        "starting" | "installing-runtime" | "downloading-runtime" | "downloading"
    )
}

pub fn matches_llamacpp_providers(value: &str) -> bool {
    matches!(value, "llamacpp" | "llama.cpp" | "llama-cpp")
}

pub const RATE_WINDOW: f64 = 8.0;
pub const RATE_MIN_ELAPSED: f64 = 0.5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        local_runtime || {},
    }
    ModelSection {
        default_field ["default"],
        name || "",
        provider => "",
    }
    Section {
        enabled,
    }
}

crate::native::inputs::required! {
    Endpoint {
        base_url,
    }
    Job {
        job_id,
        phase,
        started_at,
        status,
    }
    Out {
        done_bytes,
        pause_requested,
        phase,
        status,
        total_bytes,
    }
    Owed {
        restart,
    }
    Query {
        gpu_name,
        gpu_util_percent,
        used_bytes,
    }
    Row {
        native_context_label,
        quant_reason,
        start_window_label,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Running {
        resume ["resume"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelSection {
        default_or_name ["default", "name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Data {
        data => [],
    }
    Job {
        phase,
        total_bytes,
    }
    Running {
        pause,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_local_runtime insert ["local_runtime"] => {},
    }
    Job {
        pop_bytes_per_sec remove ["bytes_per_sec"] => null,
        pop_eta_seconds remove ["eta_seconds"] => null,
    }
    Out {
        pop_bytes_per_sec remove ["bytes_per_sec"] => null,
        pop_eta_seconds remove ["eta_seconds"] => null,
        pop_stop_generation remove ["_stop_generation"] => null,
    }
    Running {
        pop_samples remove ["samples"] => null,
    }
}

crate::native::inputs::assign! {
    Job {
        set_bytes_per_sec ["bytes_per_sec"],
        set_detail ["detail"],
        set_error ["error"],
        set_eta_seconds ["eta_seconds"],
        set_phase ["phase"],
        set_status ["status"],
        set_stop_generation ["_stop_generation"],
    }
    Out {
        set_can_pause ["can_pause"],
        set_can_resume ["can_resume"],
        set_pause_requested ["pause_requested"],
        set_percent ["percent"],
    }
    Owed {
        set_restart ["restart"],
    }
    Row {
        set_fit_summary ["fit_summary"],
    }
}

crate::native::inputs::normalized! {
    ModelSection {
        name_strip ["name"] trim false true => "",
        provider_strip_lower ["provider"] trim_lower true false => "",
    }
}
use super::_common::settings_owner;
use crate::hermes_cli::{
    web_deps::{Host, Invocation},
    web_server_sessions::Response as Reply,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

/// Monotonic timestamps are deliberately separate from the wall clock used
/// for ordering jobs. A reset byte counter starts a new transfer.
#[derive(Default)]
pub struct RateWindow(VecDeque<(f64, u64)>);
impl RateWindow {
    pub fn record(
        &mut self,
        now: f64,
        done: u64,
        total: Option<u64>,
    ) -> Option<(f64, Option<u64>)> {
        if !now.is_finite() {
            self.0.clear();
            return None;
        }
        if let Some(&(last, bytes)) = self.0.back() {
            if last > now || done < bytes {
                self.0.clear()
            } else if last == now {
                self.0.pop_back();
            }
        }
        self.0.push_back((now, done));
        while self
            .0
            .front()
            .is_some_and(|(time, _)| now - *time > RATE_WINDOW)
        {
            self.0.pop_front();
        }
        let (at, first) = self.0.front().copied()?;
        let elapsed = now - at;
        if elapsed < RATE_MIN_ELAPSED || done <= first {
            return None;
        }
        let rate = (done - first) as f64 / elapsed;
        let eta = total
            .filter(|&n| n > 0)
            .map(|n| (n.saturating_sub(done) as f64 / rate).round_ties_even() as u64);
        Some((rate, eta))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Pausing,
    Paused,
    Done,
    Error,
}
impl State {
    fn settled(self) -> bool {
        matches!(self, Self::Done | Self::Error)
    }
    fn label(self) -> &'static str {
        match self {
            Self::Running | Self::Pausing => "running",
            Self::Paused => "paused",
            Self::Done => "done",
            Self::Error => "error",
        }
    }
}
pub struct JobSpec {
    pub kind: String,
    pub target: String,
    pub model_id: Option<String>,
    pub resumable: bool,
}
struct Job {
    spec: JobSpec,
    state: State,
    phase: String,
    detail: String,
    error: Option<String>,
    started: f64,
    done: u64,
    total: Option<u64>,
    ranges: Option<Value>,
    samples: RateWindow,
    rate: Option<(f64, Option<u64>)>,
    attempt: u64,
}
impl Job {
    fn can_pause(&self) -> bool {
        self.spec.resumable && self.state == State::Running && matches_download_phases(&self.phase)
    }
    fn view(&self, id: &str) -> Value {
        let mut row = json!({"job_id":id,"kind":self.spec.kind,"target":self.spec.target,"model_id":self.spec.model_id,
 "status":self.state.label(),"phase":self.phase,"detail":self.detail,"error":self.error,
 "started_at":self.started,"done_bytes":self.done,"total_bytes":self.total,
 "pause_requested":self.state==State::Pausing,"can_pause":self.can_pause(),"can_resume":self.state==State::Paused});
        if let Some(total) = self.total {
            row["percent"] =
                json!(((self.done as f64 / total as f64 * 100.0).round_ties_even() as u64).min(100))
        }
        if let Some(ranges) = &self.ranges {
            row["ranges"] = ranges.clone()
        }
        if let Some((rate, eta)) = self.rate {
            row["bytes_per_sec"] = json!(rate);
            row["eta_seconds"] = json!(eta)
        }
        row
    }
    fn settle(&mut self, state: State) {
        self.state = state;
        self.rate = None;
        self.samples = RateWindow::default()
    }
}

#[derive(Default)]
struct Registry {
    rows: BTreeMap<String, Job>,
}
/// One registry belongs to a single profile and is retained across requests.
#[derive(Clone, Default)]
pub struct LocalJobs(Arc<Mutex<Registry>>);
impl LocalJobs {
    fn lock(&self) -> Result<MutexGuard<'_, Registry>, u16> {
        self.0.lock().map_err(|_| 503u16)
    }
    pub fn start(&self, spec: JobSpec) -> Result<JobWorker, u16> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| 503u16)?
            .as_secs_f64();
        self.start_at(spec, stamp)
    }
    pub fn start_at(&self, spec: JobSpec, started: f64) -> Result<JobWorker, u16> {
        if !started.is_finite()
            || started < 0.0
            || spec.kind.trim().is_empty()
            || spec.target.trim().is_empty()
        {
            return Err(400);
        }
        let mut reg = self.lock()?;
        // Avoid reusing an ID when two profiles start their first job.
        use std::sync::atomic::{AtomicU64, Ordering};
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| 503u16)?
            .as_millis() as u64;
        let prev = LAST
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
                last.checked_add(1).map(|n| n.max(now))
            })
            .map_err(|_| 503u16)?;
        let id = format!("{:012x}", (prev + 1).max(now));
        reg.rows.insert(
            id.clone(),
            Job {
                spec,
                state: State::Running,
                phase: "starting".into(),
                detail: String::new(),
                error: None,
                started,
                done: 0,
                total: None,
                ranges: None,
                samples: RateWindow::default(),
                rate: None,
                attempt: 1,
            },
        );
        Ok(JobWorker {
            jobs: self.clone(),
            id,
            attempt: 1,
            epoch: Instant::now(),
        })
    }
    pub fn get(&self, id: &str) -> Reply {
        let reg = self.lock()?;
        Ok(reg.rows.get(id).ok_or(404u16)?.view(id))
    }
    pub fn list(&self) -> Reply {
        let reg = self.lock()?;
        let mut rows = reg.rows.iter().collect::<Vec<_>>();
        rows.sort_by(|(a, x), (b, y)| {
            x.state
                .settled()
                .cmp(&y.state.settled())
                .then_with(|| y.started.total_cmp(&x.started))
                .then_with(|| b.cmp(a))
        });
        let active = rows.partition_point(|(_, job)| !job.state.settled());
        Ok(
            json!({"jobs":rows.into_iter().take(active+20).map(|(id,j)|j.view(id)).collect::<Vec<_>>()}),
        )
    }
    pub fn pause(&self, id: &str) -> Result<bool, u16> {
        let mut reg = self.lock()?;
        let job = reg.rows.get_mut(id).ok_or(404u16)?;
        if !job.can_pause() {
            return Ok(false);
        }
        job.state = State::Pausing;
        Ok(true)
    }
    pub fn resume(&self, id: &str) -> Result<Option<JobWorker>, u16> {
        let mut reg = self.lock()?;
        let job = reg.rows.get_mut(id).ok_or(404u16)?;
        if job.state != State::Paused {
            return Ok(None);
        }
        job.attempt = job.attempt.checked_add(1).ok_or(503u16)?;
        job.state = State::Running;
        Ok(Some(JobWorker {
            jobs: self.clone(),
            id: id.into(),
            attempt: job.attempt,
            epoch: Instant::now(),
        }))
    }
}

/// Non-cloneable ownership of one attempt. Dropping an unfinished worker
/// prevents an abandoned job from appearing to run forever.
pub struct JobWorker {
    jobs: LocalJobs,
    id: String,
    attempt: u64,
    epoch: Instant,
}
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerStop {
    Paused,
    Inactive,
    Unavailable,
}
impl JobWorker {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn attempt(&self) -> u64 {
        self.attempt
    }
    fn update(&self, f: impl FnOnce(&mut Job)) -> Result<(), WorkerStop> {
        let mut reg = self.jobs.lock().map_err(|_| WorkerStop::Unavailable)?;
        let job = reg
            .rows
            .get_mut(&self.id)
            .filter(|j| j.attempt == self.attempt)
            .ok_or(WorkerStop::Inactive)?;
        match job.state {
            State::Running => {
                f(job);
                Ok(())
            }
            State::Pausing => {
                job.settle(State::Paused);
                Err(WorkerStop::Paused)
            }
            _ => Err(WorkerStop::Inactive),
        }
    }
    pub fn checkpoint(&self) -> Result<(), WorkerStop> {
        self.update(|_| {})
    }
    pub fn step(&self, phase: &str, detail: &str) -> Result<(), WorkerStop> {
        self.update(|job| {
            if job.phase != phase {
                job.samples = RateWindow::default();
                job.rate = None
            }
            job.phase = phase.into();
            job.detail = detail.into()
        })
    }
    pub fn progress(&self, done: u64, total: u64, ranges: Value) -> Result<(), WorkerStop> {
        self.progress_at(self.epoch.elapsed().as_secs_f64(), done, total, ranges)
    }
    pub fn progress_at(
        &self,
        now: f64,
        done: u64,
        total: u64,
        ranges: Value,
    ) -> Result<(), WorkerStop> {
        self.update(|j| {
            j.done = done;
            j.total = (total > 0).then_some(total);
            j.ranges = Some(ranges);
            j.rate = j.samples.record(now, done, j.total);
        })
    }
    pub fn finish(self, detail: &str) -> Result<(), WorkerStop> {
        self.update(|j| {
            j.phase = "done".into();
            j.detail = detail.into();
            j.settle(State::Done)
        })
    }
    pub fn fail(self, public_error: &str) -> Result<(), WorkerStop> {
        self.update(|j| {
            j.error = Some(public_error.into());
            j.settle(State::Error)
        })
    }
}
impl Drop for JobWorker {
    fn drop(&mut self) {
        let _ = self.update(|j| {
            j.error = Some("Worker stopped".into());
            j.settle(State::Error)
        });
    }
}

/// Resume dispatch happens outside the registry lock. The host retains
/// the original plan and verified ranges until a terminal outcome.
pub trait JobQueue {
    fn jobs(&self) -> &LocalJobs;
    fn restart(&self, worker: JobWorker) -> Result<(), u16>;
}
pub struct JobRoutes<'a> {
    pub profiles: BTreeMap<String, &'a dyn JobQueue>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl Host for JobRoutes<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && call.principal.is_some_and(|p| p.local_owner)
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "local_models_jobs" | "local_models_job") => true,
                ("POST", "local_models_download_pause" | "local_models_download_resume") => {
                    self.writable
                }
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let queue = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let jobs = queue.jobs();
        let args = call.arguments()?;
        let op = call.request.route.operation;
        if op == "local_models_jobs" {
            return jobs.list();
        }
        if op == "local_models_job" {
            return jobs.get(args["job_id"].as_str().ok_or(422u16)?);
        }
        let id = call.json.and_then(|b| b["job_id"].as_str()).ok_or(422u16)?;
        if op == "local_models_download_pause" {
            return Ok(json!({"ok":true,"paused":jobs.pause(id)?}));
        }
        let resumed = if let Some(worker) = jobs.resume(id)? {
            queue.restart(worker)?;
            true
        } else {
            false
        };
        Ok(json!({"ok":true,"resumed":resumed}))
    }
}
