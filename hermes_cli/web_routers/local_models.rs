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
        if spec.kind == "quickstart"
            && reg
                .rows
                .values()
                .any(|j| j.spec.kind == "quickstart" && !j.state.settled())
        {
            return Err(409);
        }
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
use crate::hermes_cli::local_runtime::{
    bootstrap::staged_in,
    catalog::{recommended_entry, select_variant, CatalogEntry, QuantVariant},
    estimator::HardwareBudget,
    gguf::{model_id_from_stem, split_parts},
    hardware::NvidiaSample,
    hf_browse::{BrowseHost, Browser},
};
use std::{collections::BTreeSet, path::Path};

pub fn human_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
}
pub fn context_label(tokens: u64) -> String {
    format!("{}K", tokens / 1024)
}

pub fn hardware_view(
    b: &HardwareBudget,
    total: u64,
    available: u64,
    sample: Option<&NvidiaSample>,
) -> Value {
    let gpu = sample.filter(|_| !b.cpu_engine);
    json!({"uma":b.uma,"vram_total_bytes":b.total_device_bytes,"vram_usable_bytes":b.usable_vram_bytes,
 "ram_total_bytes":total,"ram_available_bytes":available,"vram_label":human_gb(b.total_device_bytes),
 "gpu_name":gpu.map(|g|&g.gpu_name),"gpu_util_percent":gpu.map(|g|g.gpu_util_percent),"vram_used_bytes":gpu.map(|g|g.used_bytes)})
}

pub fn staged_row(file: &Path) -> Option<Value> {
    let stem = file.file_name()?.to_str()?.strip_suffix(".gguf")?;
    let id = model_id_from_stem(stem);
    if id.is_empty() {
        return None;
    }
    let parts = split_parts(file)
        .ok()?
        .unwrap_or_else(|| vec![file.to_owned()]);
    if parts.first()?.as_path() != file {
        return None;
    }
    let size = parts.iter().try_fold(0u64, |bytes, p| {
        let meta = p.symlink_metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        bytes.checked_add(meta.len())
    })?;
    Some(json!({"id":id,"size_bytes":size,"size_label":human_gb(size)}))
}

pub fn staged_rows(dir: &Path) -> Vec<Value> {
    staged_in(dir, true)
        .iter()
        .filter_map(|p| staged_row(p))
        .collect()
}

pub fn active_model(config: &Value) -> Option<&str> {
    let m = &config["model"];
    if !matches_llamacpp_providers(&m["provider"].as_str()?.trim().to_ascii_lowercase()) {
        return None;
    }
    ["default", "name"]
        .into_iter()
        .filter_map(|key| m[key].as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
}

pub fn resident_models(router: &Value, plans: &Value, properties: &Value) -> (Value, Value) {
    let mut loaded = json!({});
    let mut placement = json!({});
    for row in router["data"].as_array().into_iter().flatten() {
        let Some(id) = row["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(status @ ("loaded" | "ready" | "loading")) = row["status"]["value"].as_str()
        else {
            continue;
        };
        loaded[id] = json!(status);
    }
    for (id, state) in loaded.as_object().into_iter().flatten() {
        let mut facts = json!({});
        if let Some(n) = plans[id]["window"].as_u64() {
            facts["window"] = json!(n);
            facts["window_label"] = json!(context_label(n));
            facts["spilled"] = json!(plans[id]["spilled"] == true)
        }
        if state != "loading" {
            let granted = &properties[id]["default_generation_settings"]["n_ctx"];
            if let Some(n) = granted
                .as_u64()
                .or_else(|| granted.as_str()?.parse().ok())
                .filter(|&n| n > 0)
            {
                facts["granted_window"] = json!(n);
                facts["granted_window_label"] = json!(context_label(n))
            }
        }
        if facts != json!({}) {
            placement[id] = facts
        }
    }
    (loaded, placement)
}

#[derive(Default)]
pub struct RuntimeStatus {
    pub config: Value,
    pub configured_tag: String,
    pub installed: Option<(String, String)>,
    pub package_current: bool,
    pub endpoint: Option<String>,
    pub router: Value,
    pub decisions: Value,
    pub properties: Value,
    pub loading: Value,
    pub models_dir: String,
    pub models: Vec<Value>,
}
impl RuntimeStatus {
    pub fn tag(&self) -> &str {
        self.installed
            .as_ref()
            .map(|(_, tag)| tag.as_str())
            .unwrap_or(&self.configured_tag)
    }
    pub fn view(&self) -> Value {
        let enabled = self.config["local_runtime"]["enabled"] == true;
        let (loaded, placement) = if self.endpoint.is_some() {
            resident_models(&self.router, &self.decisions, &self.properties)
        } else {
            (json!({}), json!({}))
        };
        let mut loading = json!({});
        for (id, row) in self.loading.as_object().into_iter().flatten() {
            if let (Some(stage), Some(value), Some(percent)) = (
                row["stage"].as_str(),
                row["value"].as_f64(),
                row["percent"].as_u64(),
            ) {
                loading[id] = json!({"stage":stage,"value":value,"percent":percent.min(100)})
            }
        }
        json!({"enabled":enabled,"tag":self.tag(),"configured_tag":self.configured_tag,
 "update_available":enabled&&self.installed.is_some()&&!self.package_current,
 "runtime_installed":self.installed.is_some(),"runtime_backend":self.installed.as_ref().map(|(b,_)|b),
 "server_running":self.endpoint.is_some(),"server_base_url":self.endpoint.as_deref().filter(|url|!url.contains(['@','?','#'])),
 "active_model_id":active_model(&self.config),"loaded_models":loaded,"loading":loading,
 "placement":placement,"models":self.models,"models_dir":self.models_dir})
    }
}

pub fn needs_engine(tag: &str, minimum: &str) -> bool {
    let build = |s: &str| s.trim_start_matches('b').parse::<u64>().ok();
    !minimum.is_empty() && !matches!((build(tag),build(minimum)),(Some(a),Some(b)) if a>=b)
}
#[derive(Default)]
pub struct Inventory {
    pub staged: BTreeSet<String>,
    pub files: BTreeSet<String>,
    pub assets: BTreeSet<String>,
}
impl Inventory {
    pub fn installed(&self, e: &CatalogEntry, v: &QuantVariant) -> bool {
        self.staged.contains(v.model_id())
            && !v.files.is_empty()
            && v.files.iter().all(|f| self.files.contains(f.local_name()))
            && e.mmproj
                .iter()
                .chain(e.mtp_head.iter())
                .all(|f| self.assets.contains(f.local_name()))
    }
}

pub struct CatalogView<'a> {
    pub entries: &'a [CatalogEntry],
    pub budget: &'a HardwareBudget,
    pub backend: &'a str,
    pub tag: &'a str,
    pub inventory: &'a Inventory,
}
impl CatalogView<'_> {
    pub fn recommendation(&self) -> Option<(String, &'static str)> {
        let candidates = self
            .entries
            .iter()
            .filter(|e| !needs_engine(self.tag, &e.min_engine))
            .cloned()
            .collect::<Vec<_>>();
        recommended_entry(&candidates, self.budget, self.backend)
            .map(|(entry, reason)| (entry.id.clone(), reason))
    }
    pub fn view(&self) -> Value {
        let pick = self.recommendation();
        let models = self
            .entries
            .iter()
            .map(|e| {
                self.row(
                    e,
                    pick.as_ref()
                        .filter(|(id, _)| id == &e.id)
                        .map(|(_, reason)| *reason),
                )
            })
            .collect::<Vec<_>>();
        json!({"models":models})
    }
    fn row(&self, e: &CatalogEntry, reason: Option<&str>) -> Value {
        let dl = e.variants.iter().find(|v| self.inventory.installed(e, v));
        let mut row = json!({"id":e.id,"display_name":e.display_name,"description":e.description,
 "native_context":e.n_ctx_train,"native_context_label":context_label(e.n_ctx_train),
 "recommended":reason.is_some(),"recommended_reason":reason,
 "downloaded":dl.is_some(),"downloaded_model_id":dl.map(QuantVariant::model_id),
 "downloaded_quant":dl.map(|v|&v.quant),"mtp":e.mtp_capable(),"vision":e.mmproj.is_some(),
 "needs_engine":needs_engine(self.tag,&e.min_engine),"min_engine":(!e.min_engine.is_empty()).then_some(&e.min_engine)});
        let Some(choice) = select_variant(e, self.budget) else {
            row["fits"] = json!(false);
            row["fit_summary"] = json!("Needs more memory than this machine has");
            if let Some(small) = e.variants.iter().min_by_key(|v| v.size_bytes()) {
                let total = e.download_bytes(small);
                row["size_bytes"] = json!(total);
                row["size_label"] = json!(human_gb(total));
                row["fit_detail"] = json!(format!(
                    "{} ({}) exceeds available device and system memory",
                    small.quant,
                    human_gb(total)
                ))
            }
            return row;
        };
        let v = choice.variant;
        let total = e.download_bytes(v);
        row["fits"] = json!(true);
        row["size_bytes"] = json!(total);
        row["size_label"] = json!(human_gb(total));
        row["model_id"] = json!(v.model_id());
        row["quant"] = json!(v.quant);
        row["quant_validated"] = json!(v.validated);
        row["variant_count"] = json!(e.variants.len());
        let why = match choice.reason_key {
            "best-large-window" => "fits with a large context window",
            "best-fits" => "fits in device memory",
            _ => "requires system memory and may run slower",
        };
        row["quant_reason"] = json!(format!("{} {why}", v.quant));
        if let Ok(d) = e.launch_plan(v, self.budget).decision {
            row["start_window"] = json!(d.window);
            row["start_window_label"] = json!(context_label(d.window));
            row["spilled"] = json!(d.spilled());
            let mut shape = if d.window >= e.n_ctx_train {
                format!("Full {} context", context_label(e.n_ctx_train))
            } else {
                format!(
                    "Starts at {} and grows toward {}",
                    context_label(d.window),
                    context_label(e.n_ctx_train)
                )
            };
            if d.spilled() {
                shape.push_str(" (uses system memory and may run slower)")
            }
            row["fit_summary"] = json!(shape)
        } else {
            row["fit_summary"] = row["quant_reason"].clone()
        }
        row
    }
}

pub trait ModelReader {
    fn status(&self) -> Result<RuntimeStatus, u16>;
    fn hardware(&self) -> Reply;
    fn catalog(&self) -> Result<CatalogView<'_>, u16>;
    /// Explicit opt-in only. The browse host checks every remote destination.
    fn browser(&self) -> Option<(&Mutex<Browser>, &dyn BrowseHost)> {
        None
    }
}
pub struct ModelViews<'a> {
    pub profiles: BTreeMap<String, &'a dyn ModelReader>,
    pub default_profile: &'a str,
}
impl Host for ModelViews<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && call.principal.is_some_and(|p| p.local_owner)
            && call.request.route.method == "GET"
            && matches!(
                call.request.route.operation,
                "local_models_status"
                    | "local_models_hardware"
                    | "local_models_catalog"
                    | "local_models_search"
                    | "local_models_search_files"
            )
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let p = self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let args = call.arguments()?;
        let op = call.request.route.operation;
        match op {
            "local_models_status" => return Ok(p.status()?.view()),
            "local_models_hardware" => return p.hardware(),
            "local_models_catalog" => return Ok(p.catalog()?.view()),
            _ => {}
        }
        let q = args["q"].as_str().unwrap_or_default().trim();
        if op == "local_models_search" && q.is_empty() {
            return Ok(json!({"hits":[]}));
        }
        let (cache, host) = p.browser().ok_or(403u16)?;
        if op == "local_models_search" {
            let hits = cache
                .lock()
                .map_err(|_| 503u16)?
                .search_models(host, q, args["limit"].as_i64().unwrap_or(20))
                .map_err(|_| 502u16)?;
            Ok(
                json!({"hits":hits.into_iter().map(|v|json!({"repo":v.repo,"downloads":v.downloads,"likes":v.likes,"updated":v.updated,"gated":v.gated})).collect::<Vec<_>>()}),
            )
        } else {
            let repo = args["repo"].as_str().ok_or(422u16)?;
            let budget = p.catalog()?.budget.policy();
            let files = cache
                .lock()
                .map_err(|_| 503u16)?
                .priced_repo_files(host, repo, budget)
                .map_err(|_| 502u16)?;
            Ok(
                json!({"files":files.into_iter().map(|g|json!({"label":g.label,"paths":g.paths,"total_bytes":g.total_bytes,"fit":g.fit})).collect::<Vec<_>>()}),
            )
        }
    }
}
use crate::hermes_cli::local_runtime::{binaries::BACKEND_PACKAGES, catalog::AssetFile};

fn valid_segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.trim() == s
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '?' | '#' | '%' | '*' | '[' | ']')
        })
}
fn repository(s: &str) -> bool {
    let mut parts = s.split('/');
    let Some(owner) = parts.next() else {
        return false;
    };
    let Some(repo) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && !owner.eq_ignore_ascii_case("NousResearch")
        && [owner, repo].iter().all(|part| {
            valid_segment(part)
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadFile {
    pub repo: String,
    pub revision: String,
    pub path: String,
    pub local_name: String,
    pub size_bytes: u64,
    pub asset: bool,
    pub optional: bool,
}
impl DownloadFile {
    fn checked(self) -> Result<Self, u16> {
        if !repository(&self.repo)
            || !self.path.split('/').all(valid_segment)
            || !valid_segment(&self.local_name)
            || !valid_segment(&self.revision)
            || !self
                .revision
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(422);
        }
        Ok(self)
    }
    fn from_asset(
        entry: &CatalogEntry,
        file: &AssetFile,
        asset: bool,
        optional: bool,
    ) -> Result<Self, u16> {
        Self {
            repo: file.repo.as_ref().unwrap_or(&entry.repo).clone(),
            revision: file.revision.clone(),
            path: file.path.clone(),
            local_name: file.local_name().into(),
            size_bytes: file.size_bytes,
            asset,
            optional,
        }
        .checked()
    }
}

pub fn catalog_files(e: &CatalogEntry, v: &QuantVariant) -> Result<Vec<DownloadFile>, u16> {
    if v.files.is_empty() {
        return Err(409);
    }
    let mut files = vec![];
    for file in &v.files {
        files.push(DownloadFile::from_asset(e, file, false, false)?)
    }
    for (maybe, optional) in [(&e.mmproj, false), (&e.draft, true), (&e.mtp_head, false)] {
        if let Some(file) = maybe {
            files.push(DownloadFile::from_asset(e, file, true, optional)?)
        }
    }
    let mut seen = BTreeSet::new();
    if files
        .iter()
        .any(|f| !seen.insert((f.asset, f.local_name.to_lowercase())))
    {
        return Err(409);
    }
    Ok(files)
}

/// Compare the complete selection to the ordered split names. This is
/// purely a path check; it cannot open any client-supplied path.
pub fn browsed_files(repo: &str, paths: &[Value]) -> Result<(String, Vec<DownloadFile>), u16> {
    let mut files = vec![];
    for item in paths {
        let path = item.as_str().ok_or(422u16)?;
        if !path.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        let name = path.rsplit('/').next().ok_or(422u16)?;
        if name.eq_ignore_ascii_case(".gguf") {
            return Err(422);
        }
        files.push(
            DownloadFile {
                repo: repo.into(),
                path: path.into(),
                local_name: name.into(),
                size_bytes: 0,
                revision: "main".into(),
                asset: false,
                optional: false,
            }
            .checked()?,
        )
    }
    let first = files.first().ok_or(422u16)?;
    let stem = Path::new(&first.local_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| valid_segment(s))
        .ok_or(422u16)?;
    let id = model_id_from_stem(stem);
    if !valid_segment(id) {
        return Err(422);
    }
    let normalized = format!("{stem}.gguf");
    if let Some(parts) = split_parts(Path::new(&normalized)).map_err(|_| 422u16)? {
        let parent = Path::new(&first.path).parent();
        if parts.len() != files.len()
            || parts.iter().zip(&files).any(|(part, file)| {
                part != Path::new(&file.local_name) || Path::new(&file.path).parent() != parent
            })
        {
            return Err(422);
        }
    } else if files.len() != 1 {
        return Err(422);
    }
    Ok((id.to_owned(), files))
}

impl<'a> CatalogView<'a> {
    pub fn target(
        &self,
        id: &str,
        exact: bool,
    ) -> Result<(&'a CatalogEntry, &'a QuantVariant), u16> {
        if !valid_segment(id) {
            return Err(400);
        }
        if let Some(e) = self.entries.iter().find(|e| e.id == id) {
            if needs_engine(self.tag, &e.min_engine) {
                return Err(409);
            }
            return Ok((e, select_variant(e, self.budget).ok_or(409u16)?.variant));
        }
        if exact {
            for e in self.entries {
                if let Some(v) = e.variants.iter().find(|v| v.model_id() == id) {
                    // An explicit download can precede the engine upgrade.
                    return Ok((e, v));
                }
            }
        }
        Err(404)
    }
    pub fn quickstart(
        &self,
        requested: Option<&str>,
    ) -> Result<(&'a CatalogEntry, &'a QuantVariant), u16> {
        if let Some(id) = requested.filter(|id| !id.is_empty()) {
            return self.target(id, false);
        }
        let (id, _) = self.recommendation().ok_or(409u16)?;
        self.target(&id, false)
    }
    pub fn deletion(&self, id: &str) -> Result<Removal, u16> {
        if !valid_segment(id) {
            return Err(400);
        }
        let models = self
            .inventory
            .files
            .iter()
            .filter(|name| {
                valid_segment(name)
                    && name
                        .strip_suffix(".gguf")
                        .is_some_and(|stem| model_id_from_stem(stem) == id)
            })
            .cloned()
            .collect::<Vec<_>>();
        if models.is_empty() {
            return Err(404);
        }
        let known = self
            .entries
            .iter()
            .find(|e| e.variants.iter().any(|v| v.model_id() == id));
        let mut assets = BTreeSet::new();
        if let Some(entry) = known {
            for file in entry
                .mmproj
                .iter()
                .chain(&entry.draft)
                .chain(&entry.mtp_head)
            {
                let name = file.local_name();
                if !valid_segment(name) || !self.inventory.assets.contains(name) {
                    continue;
                }
                let shared = self.entries.iter().any(|e| {
                    e.variants
                        .iter()
                        .any(|v| v.model_id() != id && self.inventory.staged.contains(v.model_id()))
                        && e.mmproj
                            .iter()
                            .chain(&e.draft)
                            .chain(&e.mtp_head)
                            .any(|f| f.local_name() == name)
                });
                if !shared {
                    assets.insert(name.to_owned());
                }
            }
        }
        Ok(Removal {
            model_id: id.into(),
            models,
            assets,
            forget_sideload: known.is_none(),
        })
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct Removal {
    pub model_id: String,
    pub models: Vec<String>,
    pub assets: BTreeSet<String>,
    pub forget_sideload: bool,
}

/// Actions that need a host capability. No executable, URL, destination
/// directory or shell fragment is accepted from a dashboard request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalPlan {
    Runtime {
        backend: String,
        tag: String,
    },
    Download {
        model: String,
        files: Vec<DownloadFile>,
        browsed: bool,
    },
    Setup {
        requested: Option<String>,
        backend: String,
        model: String,
        install: bool,
        files: Vec<DownloadFile>,
    },
    Activate {
        model: String,
    },
}

pub struct SideloadResult {
    pub present: bool,
    pub companions: BTreeSet<String>,
}
pub trait LocalControl: JobQueue {
    fn managed(&self) -> bool;
    fn catalog(&self) -> Result<CatalogView<'_>, u16>;
    fn runtime(&self, requested: Option<&str>) -> Result<(String, String, bool), u16>;
    /// Bind this plan to the worker ID before returning. Recheck authorization
    /// and the stop generation before starting a server or changing defaults.
    fn enqueue(&self, worker: JobWorker, plan: LocalPlan) -> Result<(), u16>;
    fn server(&self, enabled: bool) -> Result<(), u16>;
    fn eject(&self, id: &str) -> Result<(), u16>;
    /// Revalidate the inventory before deleting files and clearing the model's
    /// growth override. Never unlink external sideload companion files.
    fn remove(&self, removal: Removal) -> Result<(), u16>;
    /// Only host-approved, user-selected files can cross this boundary.
    fn sideload(&self, _source: &Path) -> Result<SideloadResult, u16> {
        Err(403)
    }
    fn allow_repository(&self, _repo: &str) -> bool {
        false
    }
}

fn queue_plan(p: &dyn LocalControl, spec: JobSpec, plan: LocalPlan, mut reply: Value) -> Reply {
    let worker = p.jobs().start(spec)?;
    reply["job_id"] = json!(worker.id());
    p.enqueue(worker, plan)?;
    Ok(reply)
}
fn ready(model: &str) -> Reply {
    Ok(json!({"job_id":null,"already_downloaded":true,"model_id":model}))
}
fn runtime_target(
    p: &dyn LocalControl,
    request: Option<&str>,
) -> Result<(String, String, bool), u16> {
    let known = |s: &str| BACKEND_PACKAGES.iter().any(|(key, _)| *key == s);
    if request.is_some_and(|s| s != "auto" && !known(s)) {
        return Err(400);
    }
    let result = p.runtime(request)?;
    if !known(&result.0)
        || request.is_some_and(|s| s != "auto" && s != result.0)
        || !valid_segment(&result.1)
    {
        return Err(409);
    }
    Ok(result)
}
fn has_file(inventory: &Inventory, f: &DownloadFile) -> bool {
    if f.asset {
        inventory.assets.contains(&f.local_name)
    } else {
        inventory.files.contains(&f.local_name)
    }
}
fn setup_plan(p: &dyn LocalControl, id: Option<&str>) -> Result<(JobSpec, LocalPlan, Value), u16> {
    let catalog = p.catalog()?;
    let (e, v) = catalog.quickstart(id)?;
    let (backend, _, installed) = runtime_target(p, None)?;
    let mut files = catalog_files(e, v)?;
    if files.iter().all(|f| has_file(catalog.inventory, f)) {
        files.clear()
    }
    let total = files
        .iter()
        .try_fold(0u64, |bytes, f| bytes.checked_add(f.size_bytes))
        .ok_or(409u16)?;
    let response = json!({"model_id":e.id,"display_name":e.display_name,"needs_runtime":!installed,"needs_download":!files.is_empty(),"download_bytes":total});
    let spec = JobSpec {
        kind: "quickstart".into(),
        target: e.display_name.clone(),
        model_id: Some(e.id.clone()),
        resumable: true,
    };
    Ok((
        spec,
        LocalPlan::Setup {
            requested: id.map(str::to_owned),
            backend,
            model: v.model_id().into(),
            install: !installed,
            files,
        },
        response,
    ))
}

impl LocalActions<'_> {
    fn prepare_setup(&self, p: &dyn LocalControl, id: Option<&str>) -> Reply {
        let (spec, plan, mut response) = setup_plan(p, id)?;
        // Profiles share one engine. Keep host callbacks outside the critical section.
        let registries = self
            .profiles
            .values()
            .map(|control| control.jobs())
            .collect::<Vec<_>>();
        let selected = p.jobs();
        let worker = {
            static ADMISSION: Mutex<()> = Mutex::new(());
            let _guard = ADMISSION.lock().map_err(|_| 503u16)?;
            for registry in registries {
                if registry
                    .lock()?
                    .rows
                    .values()
                    .any(|j| j.spec.kind == "quickstart" && !j.state.settled())
                {
                    return Err(409);
                }
            }
            selected.start(spec)?
        };
        response["job_id"] = json!(worker.id());
        p.enqueue(worker, plan)?;
        Ok(response)
    }
}

impl JobWorker {
    /// The installed runtime can report a different device budget. Re-select
    /// before transferring weights and keep the same job and pause handle.
    pub fn after_install(&self, p: &dyn LocalControl, plan: &LocalPlan) -> Result<LocalPlan, u16> {
        let LocalPlan::Setup {
            requested,
            install: true,
            ..
        } = plan
        else {
            return Err(409);
        };
        if !Arc::ptr_eq(&self.jobs.0, &p.jobs().0) || p.managed() {
            return Err(403);
        }
        let (spec, next, _) = setup_plan(p, requested.as_deref())?;
        if !matches!(next, LocalPlan::Setup { install: false, .. }) {
            return Err(409);
        }
        let mut changed = false;
        self.update(|job| {
            if job.spec.kind != "quickstart"
                || !matches!(
                    job.phase.as_str(),
                    "starting" | "installing-runtime" | "downloading-runtime"
                )
            {
                return;
            }
            job.spec = spec;
            job.phase = if matches!(&next,LocalPlan::Setup{files,..}if files.is_empty()) {
                "starting-server"
            } else {
                "downloading"
            }
            .into();
            job.detail.clear();
            job.done = 0;
            job.total = None;
            job.ranges = None;
            job.samples = RateWindow::default();
            job.rate = None;
            changed = true;
        })
        .map_err(|stop| {
            if stop == WorkerStop::Unavailable {
                503u16
            } else {
                409u16
            }
        })?;
        if !changed {
            return Err(409);
        }
        Ok(next)
    }
}
fn prepare_download(p: &dyn LocalControl, id: &str) -> Reply {
    let catalog = p.catalog()?;
    let (entry, v) = catalog.target(id, true)?;
    let files = catalog_files(entry, v)?;
    if files.iter().all(|f| has_file(catalog.inventory, f)) {
        return ready(v.model_id());
    }
    let spec = JobSpec {
        kind: "model-download".into(),
        target: format!("{} ({})", entry.display_name, v.quant),
        model_id: Some(entry.id.clone()),
        resumable: true,
    };
    queue_plan(
        p,
        spec,
        LocalPlan::Download {
            model: v.model_id().into(),
            files,
            browsed: false,
        },
        json!({"model_id":v.model_id()}),
    )
}

fn prepare_browsed(p: &dyn LocalControl, body: &Value) -> Reply {
    let repo = body["repo"].as_str().ok_or(422u16)?;
    let (id, files) = browsed_files(repo, body["paths"].as_array().ok_or(422u16)?)?;
    if !p.allow_repository(repo) {
        return Err(403);
    }
    if p.catalog()?.inventory.staged.contains(&id) {
        return ready(&id);
    }
    let spec = JobSpec {
        kind: "model-download".into(),
        target: format!("{id} (from {repo})"),
        model_id: Some(id.clone()),
        resumable: true,
    };
    queue_plan(
        p,
        spec,
        LocalPlan::Download {
            model: id.clone(),
            files,
            browsed: true,
        },
        json!({"model_id":id}),
    )
}

fn sideload_request(p: &dyn LocalControl, body: &Value) -> Reply {
    let raw = body["path"].as_str().ok_or(422u16)?;
    let source = Path::new(raw);
    if !source.is_absolute()
        || raw.chars().any(char::is_control)
        || raw.split('/').any(|part| matches!(part, "." | ".."))
        || !source
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("gguf"))
    {
        return Err(422);
    }
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| valid_segment(s))
        .ok_or(422u16)?;
    let saved = p.sideload(source)?;
    if saved.present {
        return Ok(json!({"ok":true,"model_id":stem,"already_present":true}));
    }
    let companions = saved
        .companions
        .into_iter()
        .filter(|s| matches!(s.as_str(), "mmproj" | "mtp_head"))
        .collect::<Vec<_>>();
    Ok(json!({"ok":true,"model_id":stem,"companions":companions}))
}
pub struct LocalActions<'a> {
    pub profiles: BTreeMap<String, &'a dyn LocalControl>,
    pub default_profile: &'a str,
    pub writable: bool,
}
impl Host for LocalActions<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        self.writable
            && settings_owner(call, self.default_profile).is_ok()
            && call.principal.is_some_and(|p| p.local_owner)
            && match call.request.route.method {
                "POST" => matches!(
                    call.request.route.operation,
                    "local_models_runtime_install"
                        | "local_models_download"
                        | "local_models_quickstart"
                        | "local_models_server"
                        | "local_models_eject"
                        | "local_models_activate"
                        | "local_models_download_browsed"
                        | "local_models_sideload"
                ),
                "DELETE" => call.request.route.operation == "local_models_delete",
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let args = call.arguments()?;
        let p = *self
            .profiles
            .get(settings_owner(&call, self.default_profile)?)
            .ok_or(404u16)?;
        let op = call.request.route.operation;
        if op != "local_models_eject" && p.managed() {
            return Err(409);
        }
        if op == "local_models_delete" {
            let id = args["model_id"].as_str().ok_or(422u16)?;
            p.remove(p.catalog()?.deletion(id)?)?;
            return Ok(json!({"ok":true}));
        }
        let body = call.json.ok_or(422u16)?;
        if !body.is_object() {
            return Err(422);
        }
        let model = body["model_id"].as_str();
        if op == "local_models_quickstart" && !body["model_id"].is_null() && model.is_none() {
            return Err(422);
        }
        if op == "local_models_runtime_install"
            && !body["backend"].is_null()
            && !body["backend"].is_string()
        {
            return Err(422);
        }
        match op {
            "local_models_runtime_install" => {
                let (backend, tag, _) = runtime_target(p, body["backend"].as_str())?;
                let spec = JobSpec {
                    kind: "runtime-install".into(),
                    target: format!("llama.cpp {tag} ({backend})"),
                    model_id: None,
                    resumable: true,
                };
                let reply = json!({"tag":tag,"backend":backend});
                queue_plan(p, spec, LocalPlan::Runtime { backend, tag }, reply)
            }
            "local_models_server" => {
                let action = body["action"]
                    .as_str()
                    .ok_or(422u16)?
                    .trim()
                    .to_ascii_lowercase();
                match action.as_str() {
                    "start" => p.server(true)?,
                    "stop" => p.server(false)?,
                    _ => return Err(400),
                }
                Ok(json!({"ok":true,"action":action}))
            }
            "local_models_eject" => {
                let id = model.filter(|s| valid_segment(s)).ok_or(400u16)?;
                p.eject(id)?;
                Ok(json!({"ok":true}))
            }
            "local_models_activate" => {
                let id = model.filter(|s| valid_segment(s)).ok_or(400u16)?;
                if !p.catalog()?.inventory.staged.contains(id) {
                    return Err(404);
                }
                let spec = JobSpec {
                    kind: "model-activate".into(),
                    target: id.into(),
                    model_id: Some(id.into()),
                    resumable: false,
                };
                queue_plan(p, spec, LocalPlan::Activate { model: id.into() }, json!({}))
            }
            "local_models_download" => prepare_download(p, model.ok_or(422u16)?),
            "local_models_quickstart" => self.prepare_setup(p, model),
            "local_models_download_browsed" => prepare_browsed(p, body),
            "local_models_sideload" => sideload_request(p, body),
            _ => Err(403),
        }
    }
}
