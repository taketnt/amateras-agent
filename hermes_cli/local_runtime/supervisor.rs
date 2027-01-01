//! Host-driven llama-server lifecycle. No ambient keys, socket use, worker
//! threads or automatic inference. Handles, not bare PIDs, own processes.
use super::{
    binaries::runtimes_root,
    endpoint::child_query,
    processes::{spawn_server, ProcessHost},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

pub const DEFAULT_PORT: u16 = 18434;
pub const IDLE_UNLOAD_S: f64 = 900.;
pub const RESTART_BACKOFF_S: [u64; 4] = [1, 5, 15, 60];
pub fn state_path(home: &Path) -> PathBuf {
    runtimes_root(home).join("server.json")
}
pub fn api_key_path(home: &Path) -> PathBuf {
    runtimes_root(home).join(".api_key")
}
pub fn direct_io_args(help: &str) -> Vec<String> {
    if help.contains("--load-mode") {
        vec!["--load-mode".into(), "dio".into()]
    } else if help.contains("--direct-io") {
        vec!["-dio".into()]
    } else {
        vec![]
    }
}
pub fn mask_argv_secrets(args: &[String]) -> Vec<String> {
    let mut redact = false;
    args.iter()
        .map(|s| {
            let previous = redact;
            redact = s == "--api-key";
            if previous {
                "***".into()
            } else if s.starts_with("--api-key=") {
                "--api-key=***".into()
            } else {
                s.clone()
            }
        })
        .collect()
}
fn resident(s: &str) -> bool {
    matches!(s, "ready" | "loaded")
}
#[derive(Debug, Clone, Copy)]
pub enum ProbeError {
    BadRequest,
    Unavailable,
}
pub trait SupervisorHost: ProcessHost {
    fn available_port(&mut self, preferred: u16) -> Option<u16>;
    /// Inspect only approved, pinned executables. Arrange mandatory local
    /// authentication privately for the next owned spawn. No keys in argv.
    fn prepare_private_launch(&mut self, binary: &Path, port: u16) -> Result<String, String>;
    fn publish_owned(&mut self, p: &Self::Process, base: &str) -> bool;
    fn clear_owned(&mut self, p: &Self::Process);
    fn running(&self, p: &Self::Process) -> bool;
    fn wait_or_cancel(&mut self, duration: Duration) -> bool;
    fn approve_request(
        &mut self,
        p: &Self::Process,
        port: u16,
        route: &str,
        body: Option<&Value>,
    ) -> bool;
    /// Check listener identity again, forbid redirects. Return metrics as a JSON string.
    fn request(
        &mut self,
        p: &Self::Process,
        port: u16,
        route: &str,
        body: Option<&Value>,
        timeout: u64,
    ) -> Result<Value, ProbeError>;
    fn approve_stop_owned(&mut self, p: &Self::Process) -> bool;
    fn approve_restart(&mut self, binary: &Path) -> bool;
}
#[derive(Default)]
pub struct IdleClock {
    since: BTreeMap<String, f64>,
    totals: BTreeMap<String, Vec<String>>,
}
impl IdleClock {
    fn forget(&mut self, id: &str) {
        self.since.remove(id);
        self.totals.remove(id);
    }
    pub fn observe(&mut self, id: &str, slots: &Value, metrics: &str, now: f64) -> Option<bool> {
        if !now.is_finite() {
            return None;
        }
        for slot in slots.as_array()? {
            if slot["is_processing"].as_bool()? {
                self.since.remove(id);
                return Some(false);
            }
        }
        let mut totals = vec![];
        for line in metrics.lines() {
            if line.starts_with("llamacpp:requests_processing") {
                let value = line.split_whitespace().last()?.parse::<f64>().ok()?;
                if value != 0. {
                    self.since.remove(id);
                    return Some(false);
                }
            }
            if line.starts_with("llamacpp:prompt_tokens_total ")
                || line.starts_with("llamacpp:tokens_predicted_total ")
            {
                totals.push(line.to_owned());
            }
        }
        if !totals.is_empty() {
            totals.sort();
            if self.totals.get(id).is_some_and(|old| old != &totals) {
                self.since.insert(id.into(), now);
            }
            self.totals.insert(id.into(), totals);
        }
        self.since.entry(id.into()).or_insert(now);
        Some(true)
    }
    pub fn expired(&self, id: &str, now: f64) -> bool {
        self.since
            .get(id)
            .is_some_and(|t| now - *t >= IDLE_UNLOAD_S)
    }
}
pub struct LlamaServerSupervisor<H: SupervisorHost> {
    pub binary: PathBuf,
    pub models_dir: PathBuf,
    pub preset_path: Option<PathBuf>,
    pub models_max: usize,
    pub port: u16,
    pub primary_model: Option<String>,
    pub refit_budget: Option<(u64, Option<u64>)>,
    owned: Option<(H::Process, Option<H::Job>)>,
    idle: IdleClock,
    restarts: usize,
    stopping: bool,
}
impl<H: SupervisorHost> LlamaServerSupervisor<H> {
    pub fn new(
        binary: PathBuf,
        models_dir: PathBuf,
        preset_path: Option<PathBuf>,
        models_max: usize,
        port: u16,
    ) -> Self {
        Self {
            binary,
            models_dir,
            preset_path,
            models_max,
            port,
            primary_model: None,
            refit_budget: None,
            owned: None,
            idle: IdleClock::default(),
            restarts: 0,
            stopping: false,
        }
    }
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
    pub fn running(&self, h: &H) -> bool {
        self.owned.as_ref().is_some_and(|(p, _)| h.running(p))
    }
    fn query(
        &self,
        h: &mut H,
        route: &str,
        body: Option<Value>,
        timeout: u64,
    ) -> Result<Value, ProbeError> {
        let Some((p, _)) = &self.owned else {
            return Err(ProbeError::Unavailable);
        };
        if !h.running(p) || !h.approve_request(p, self.port, route, body.as_ref()) {
            return Err(ProbeError::Unavailable);
        }
        h.request(p, self.port, route, body.as_ref(), timeout)
    }
    pub fn start(&mut self, h: &mut H, timeout: u64) -> Result<(), String> {
        if self.owned.is_some() {
            return Err("server already owned".into());
        }
        if !self.binary.is_absolute() || !self.models_dir.is_absolute() || self.models_max == 0 {
            return Err("invalid server settings".into());
        }
        if self.port == 0 {
            self.port = h
                .available_port(DEFAULT_PORT)
                .filter(|n| *n > 0)
                .ok_or("no local port available")?;
        }
        let help = h.prepare_private_launch(&self.binary, self.port)?;
        let mut args = vec![
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            self.port.to_string(),
            "--models-max".into(),
            self.models_max.to_string(),
            "--models-autoload".into(),
            "--metrics".into(),
            "--slots".into(),
            "--no-ui".into(),
            "--jinja".into(),
        ];
        args.extend(direct_io_args(&help));
        let (key, path) = match &self.preset_path {
            Some(p) if p.is_absolute() && p.is_file() && !p.is_symlink() => ("--models-preset", p),
            Some(_) => return Err("invalid launch preset".into()),
            None => ("--models-dir", &self.models_dir),
        };
        args.extend([
            key.into(),
            path.to_str().ok_or("non-UTF8 model path")?.to_owned(),
        ]);
        let owned = spawn_server(h, &self.binary, &args, &BTreeMap::new(), true)?;
        self.stopping = false;
        self.owned = Some(owned);
        let base = self.base_url();
        let registered = self
            .owned
            .as_ref()
            .is_some_and(|(p, _)| h.publish_owned(p, &base));
        if registered {
            let started = std::time::Instant::now();
            for _ in 0..timeout {
                if !self.running(h) || started.elapsed() >= Duration::from_secs(timeout) {
                    break;
                }
                if self.query(h, "/health", None, 3).is_ok() {
                    return Ok(());
                }
                if !h.wait_or_cancel(Duration::from_secs(1)) {
                    break;
                }
            }
        }
        self.stop(h)?;
        Err("local server failed its ownership or health check".into())
    }
    pub fn stop(&mut self, h: &mut H) -> Result<(), String> {
        self.stopping = true;
        if let Some((p, _)) = &mut self.owned {
            if !h.approve_stop_owned(p) {
                return Err("owned process cleanup denied".into());
            }
            h.kill_and_wait(p, 15);
            if h.running(p) {
                return Err("owned process still running".into());
            }
            h.clear_owned(p);
        }
        self.owned = None;
        self.idle = IdleClock::default();
        Ok(())
    }
    /// Called by a host scheduler. A crash never authorizes a new spawn.
    pub fn watch_once(&mut self, h: &mut H) -> Result<bool, String> {
        if self.stopping || self.owned.is_none() || self.running(h) {
            return Ok(false);
        }
        if !h.approve_restart(&self.binary) {
            return Ok(false);
        }
        let delay = RESTART_BACKOFF_S[self.restarts.min(3)];
        if !h.wait_or_cancel(Duration::from_secs(delay)) {
            return Ok(false);
        }
        self.restarts = self.restarts.saturating_add(1);
        self.stop(h)?;
        self.start(h, 120)?;
        if let Some(model) = self.primary_model.clone() {
            self.ensure_model_ready(h, &model, 600)?;
        }
        Ok(true)
    }
    pub fn models(&self, h: &mut H, timeout: u64) -> Result<BTreeMap<String, String>, String> {
        let v = self
            .query(h, "/models", None, timeout)
            .map_err(|_| "model list unavailable")?;
        let mut rows = BTreeMap::new();
        for m in v["data"].as_array().ok_or("invalid model list")? {
            let id = m["id"].as_str().ok_or("invalid model id")?;
            rows.insert(
                id.into(),
                m["status"]["value"].as_str().unwrap_or("unknown").into(),
            );
        }
        Ok(rows)
    }
    pub fn load_model(&self, h: &mut H, id: &str, timeout: u64) -> Result<(), String> {
        self.query(h, "/models/load", Some(json!({"model":id})), timeout)
            .map(|_| ())
            .map_err(|_| "model load failed".into())
    }
    pub fn reload_presets(&self, h: &mut H) -> Result<(), String> {
        self.query(h, "/models?reload=1", None, 10)
            .map(|_| ())
            .map_err(|_| "preset reload failed".into())
    }
    pub fn unload_model(&self, h: &mut H, id: &str) -> Result<(), String> {
        self.query(h, "/models/unload", Some(json!({"model":id})), 120)
            .map_err(|_| "model unload failed")?;
        for _ in 0..50 {
            if !self
                .models(h, 3)?
                .get(id)
                .is_some_and(|s| resident(s) || s == "unloading")
            {
                return Ok(());
            }
            if !h.wait_or_cancel(Duration::from_millis(300)) {
                break;
            }
        }
        Err("model unload not confirmed".into())
    }
    pub fn ensure_model_ready(&self, h: &mut H, id: &str, timeout: u64) -> Result<bool, String> {
        let models = self.models(h, 30)?;
        let state = models
            .get(id)
            .ok_or("model not present in models directory")?;
        if resident(state) {
            return Ok(true);
        }
        self.load_model(h, id, timeout)?;
        Ok(self.models(h, 30)?.get(id).is_some_and(|s| resident(s)))
    }
    fn probe(&mut self, h: &mut H, id: &str, now: Option<f64>) -> Option<bool> {
        let query = child_query(id);
        let slots = self.query(h, &format!("/slots?{query}"), None, 30).ok()?;
        if slots.as_array()?.iter().any(|s| s["is_processing"] == true) {
            if now.is_some() {
                self.idle.since.remove(id);
            }
            return Some(false);
        }
        let metrics = self.query(h, &format!("/metrics?{query}"), None, 10).ok()?;
        match now {
            Some(t) => self.idle.observe(id, &slots, metrics.as_str()?, t),
            None => IdleClock::default().observe(id, &slots, metrics.as_str()?, 0.),
        }
    }
    pub fn is_idle(&mut self, h: &mut H, model: Option<&str>) -> bool {
        if let Some(id) = model {
            return self.probe(h, id, None) == Some(true);
        }
        let Ok(rows) = self.models(h, 30) else {
            return false;
        };
        rows.into_iter()
            .filter(|(_, s)| resident(s))
            .all(|(id, _)| self.probe(h, &id, None) == Some(true))
    }
    pub fn sweep_idle(&mut self, h: &mut H, now: f64) -> Vec<String> {
        let mut unloaded = vec![];
        let Ok(rows) = self.models(h, 30) else {
            return unloaded;
        };
        self.idle.since.retain(|id, _| rows.contains_key(id));
        self.idle.totals.retain(|id, _| rows.contains_key(id));
        for (id, state) in rows {
            if !resident(&state) {
                self.idle.forget(&id);
                continue;
            }
            if self.probe(h, &id, Some(now)) == Some(true)
                && self.idle.expired(&id, now)
                && self.unload_model(h, &id).is_ok()
            {
                self.idle.forget(&id);
                unloaded.push(id);
            }
        }
        unloaded
    }
}
crate::native::inputs::fields! {
    Msg {
        content || "",
        reasoning_content || "",
    }
}

crate::native::inputs::required! {
    Resp {
        choices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_unload_after_activity() {
        let mut clock = IdleClock::default();
        assert_eq!(
            clock.observe("m", &json!([]), "llamacpp:prompt_tokens_total 1", 0.),
            Some(true)
        );
        assert!(clock.expired("m", 900.));
        clock.observe("m", &json!([]), "llamacpp:prompt_tokens_total 2", 901.);
        assert!(!clock.expired("m", 902.));
        assert_eq!(
            clock.observe("m", &json!([]), "llamacpp:requests_processing 1", 1802.),
            Some(false)
        );
        assert!(!clock.expired("m", 1803.));
    }
    #[test]
    fn flags() {
        assert_eq!(
            direct_io_args("--load-mode --direct-io"),
            vec!["--load-mode", "dio"]
        );
        assert_eq!(
            mask_argv_secrets(&["--api-key".into(), "x".into(), "--api-key=x".into()]),
            vec!["--api-key", "***", "--api-key=***"]
        );
    }
}
