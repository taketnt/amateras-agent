//! A single explicitly owned router per runtime root. A scheduler drives
//! watch and maintenance ticks; no downloads or inference during startup.
use super::{
    binaries::{self, Engine, Packages},
    endpoint::state_endpoint,
    gguf::model_id_from_stem,
    presets::read_preset_decisions,
    recovery::{stop_recorded_orphan, RecoveryHost},
    sideload::is_companion_file,
    supervisor::{LlamaServerSupervisor, SupervisorHost},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

pub const SWEEP_EVERY_S: f64 = 120.;
pub const REFIT_EVERY_S: f64 = 30.;
pub const REFIT_STEP_BYTES: u64 = 256 << 20;
pub fn models_dir(home: &Path) -> PathBuf {
    home.join("models")
}
pub fn assets_dir(home: &Path) -> PathBuf {
    models_dir(home).join("assets")
}
pub fn detect_gpu_vendor(nvidia: Option<&str>, class: Option<&str>) -> Option<String> {
    if let Some(name) = nvidia.filter(|s| !s.is_empty()) {
        return Some(format!("nvidia {name}"));
    }
    class
        .filter(|v| matches!(*v, "nvidia" | "amd" | "intel"))
        .map(str::to_owned)
}
fn ggufs(dir: &Path) -> Vec<PathBuf> {
    if dir.is_symlink() {
        return vec![];
    }
    let mut paths = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "gguf") && p.is_file() && !p.is_symlink())
        .collect::<Vec<_>>();
    paths.sort();
    paths
}
fn split(name: &str) -> Option<(&str, u32, u32)> {
    let (prefix, n) = name.strip_suffix(".gguf")?.rsplit_once("-of-")?;
    let (stem, i) = prefix.rsplit_once('-')?;
    if [n, i]
        .iter()
        .any(|v| v.len() != 5 || !v.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((stem, i.parse().ok()?, n.parse().ok()?))
}
pub fn staged_in(dir: &Path, require_complete: bool) -> Vec<PathBuf> {
    let found = ggufs(dir);
    let files = found
        .iter()
        .filter(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| !is_companion_file(s, &found))
        })
        .cloned()
        .collect::<Vec<_>>();
    let names: HashSet<_> = files
        .iter()
        .filter_map(|p| p.file_name()?.to_str().map(str::to_owned))
        .collect();
    files
        .into_iter()
        .filter(|p| {
            let Some((stem, i, n)) = p.file_name().and_then(|s| s.to_str()).and_then(split) else {
                return true;
            };
            i == 1
                && (!require_complete
                    || (2..=n)
                        .all(|part| names.contains(&format!("{stem}-{part:05}-of-{n:05}.gguf"))))
        })
        .collect()
}
pub fn staged_models(home: &Path) -> Vec<PathBuf> {
    staged_in(&models_dir(home), true)
}
pub fn staged_model_ids(home: &Path) -> Vec<String> {
    staged_models(home)
        .iter()
        .filter_map(|p| Some(model_id_from_stem(p.file_stem()?.to_str()?).to_string()))
        .collect()
}
pub fn presets_stale(home: &Path, preset: &Path) -> bool {
    let known = read_preset_decisions(preset);
    staged_model_ids(home).iter().any(|id| match known.get(id) {
        None => true,
        Some(p) => {
            p.refusal.is_none()
                && p.keys
                    .as_ref()
                    .and_then(|k| k.get("model"))
                    .is_none_or(|s| s.is_empty())
        }
    })
}
pub type Budget = (u64, Option<u64>);
pub fn budget_changed(old: Option<Budget>, new: Budget) -> bool {
    old.is_none_or(|(usable, room)| room != new.1 || usable.abs_diff(new.0) >= REFIT_STEP_BYTES)
}
pub trait BootHost: Packages + SupervisorHost + RecoveryHost {
    /// Exclusive cross-process guard. Drop must unlock.
    type BootLock;
    fn boot_lock(&mut self, path: &Path, timeout_seconds: u64) -> Result<Self::BootLock, String>;
    fn approve_boot(&mut self, home: &Path, force: bool) -> bool;
    fn profile_has_identity(&self, _path: &Path) -> bool {
        false
    }
    /// Perform an approved, no-overwrite local move. A false result leaves source intact.
    fn adopt_model(&mut self, _src: &Path, _dest: &Path) -> bool {
        false
    }
    fn admitted_residents(&mut self, _dir: &Path, configured: usize, _tag: &str) -> usize {
        configured
    }
    /// Generate and atomically persist the launch policy at the requested path.
    fn generate_presets(
        &mut self,
        dir: &Path,
        path: &Path,
        residents: usize,
        tag: &str,
    ) -> Result<bool, String>;
    fn launch_budget(&mut self) -> Option<Budget> {
        None
    }
    fn replan(
        &mut self,
        _models: &Path,
        _residents: usize,
        _tag: &str,
        _budget: Budget,
    ) -> Option<String> {
        None
    }
    fn store_presets(&mut self, _path: &Path, _text: &str) -> bool {
        false
    }
}
pub fn adopt_legacy_models(home: &Path, h: &mut impl BootHost) -> Vec<PathBuf> {
    let profiles = home.join("profiles");
    if profiles.is_symlink() {
        return vec![];
    }
    let mut dirs = fs::read_dir(&profiles)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect::<Vec<_>>();
    dirs.sort();
    let mut moved = vec![];
    for dir in dirs {
        if dir.is_symlink()
            || !dir.is_dir()
            || dir
                .file_name()
                .is_none_or(|s| s.to_string_lossy().starts_with('.'))
            || !h.profile_has_identity(&dir)
        {
            continue;
        }
        let old = dir.join("models");
        if old.is_symlink() || models_dir(home).is_symlink() {
            continue;
        }
        for (src, dst) in [
            (old.clone(), models_dir(home)),
            (old.join("assets"), assets_dir(home)),
        ] {
            if dst.is_symlink() {
                continue;
            }
            for p in ggufs(&src) {
                let Some(name) = p.file_name() else { continue };
                let dest = dst.join(name);
                if !dest.exists() && !dest.is_symlink() && h.adopt_model(&p, &dest) {
                    moved.push(dest);
                }
            }
        }
    }
    moved
}
pub struct LocalRuntime<H: BootHost> {
    host: H,
    home: PathBuf,
    supervisor: Option<LlamaServerSupervisor<H>>,
    engine: Option<Engine>,
    left: HashSet<PathBuf>,
    last_sweep: f64,
    last_refit: f64,
}
impl<H: BootHost> LocalRuntime<H> {
    pub fn new(home: PathBuf, host: H) -> Self {
        Self {
            home,
            host,
            supervisor: None,
            engine: None,
            left: HashSet::new(),
            last_sweep: 0.,
            last_refit: 0.,
        }
    }
    pub fn serving_engine(&self) -> Option<&Engine> {
        self.engine.as_ref()
    }
    pub fn get_supervisor(&self) -> Option<&LlamaServerSupervisor<H>> {
        self.supervisor.as_ref()
    }
    pub fn with_supervisor<T>(
        &mut self,
        f: impl FnOnce(&mut LlamaServerSupervisor<H>, &mut H) -> T,
    ) -> Option<T> {
        self.supervisor.as_mut().map(|sup| f(sup, &mut self.host))
    }
    pub fn ensure_local_runtime(
        &mut self,
        config: &Value,
        force: bool,
        now: f64,
    ) -> Result<bool, String> {
        let cfg = &config["local_runtime"];
        if !force && cfg["enabled"] != true {
            return Ok(false);
        }
        if let Some(s) = &self.supervisor {
            return Ok(s.running(&self.host));
        }
        if !now.is_finite()
            || !self.home.is_absolute()
            || self.home.is_symlink()
            || self.home.join("runtimes").is_symlink()
        {
            return Err("invalid runtime scope".into());
        }
        let root = binaries::runtimes_root(&self.home);
        let dir = models_dir(&self.home);
        if root.is_symlink()
            || dir.is_symlink()
            || self.host.runtime_root() != root
            || self.host.models_dir() != dir
        {
            return Err("runtime scope mismatch".into());
        }
        if !self.host.approve_boot(&self.home, force) {
            return Err("local launch denied".into());
        }
        let _guard = self.host.boot_lock(&root.join("boot.lock"), 130)?;
        adopt_legacy_models(&self.home, &mut self.host);
        if !force && staged_models(&self.home).is_empty() {
            return Ok(false);
        }
        let preset = root.join("presets.ini");
        if preset.is_symlink() {
            return Err("linked preset refused".into());
        }
        if state_endpoint(&self.host).is_some() && !presets_stale(&self.home, &preset) {
            return Ok(false);
        }
        if !stop_recorded_orphan(&mut self.host) {
            return Ok(false);
        }
        let backend = cfg["backend"].as_str().unwrap_or("auto");
        let mut engine = binaries::installed_engine(&self.host, backend, true);
        if engine.is_none() {
            for candidate in binaries::candidates(
                backend,
                self.host.gpu_vendor(),
                self.host.target(),
                self.host.pinned_cuda_driver_reason().is_some(),
            )? {
                if binaries::adopt_legacy_engine(
                    &mut self.host,
                    &self.home,
                    &candidate,
                    &mut self.left,
                ) {
                    engine = binaries::installed_engine(&self.host, backend, true);
                    break;
                }
            }
        }
        let Some(engine) = engine else {
            return Ok(false);
        };
        let number = |key: &str, default: u64| -> Result<u64, String> {
            let v = &cfg[key];
            if v.is_null() {
                return Ok(default);
            }
            v.as_u64()
                .or_else(|| v.as_str()?.trim().parse().ok())
                .ok_or_else(|| format!("invalid {key}"))
        };
        let configured =
            usize::try_from(number("models_max", 4)?).map_err(|_| "models_max too large")?;
        let port = u16::try_from(number("port", 0)?).map_err(|_| "invalid port")?;
        if configured == 0 {
            return Err("models_max must be positive".into());
        }
        let cap = self
            .host
            .admitted_residents(&dir, configured, &engine.tag)
            .min(configured);
        if cap == 0 {
            return Err("insufficient memory for model".into());
        }
        let path = match self.host.generate_presets(&dir, &preset, cap, &engine.tag) {
            Ok(true) => Some(preset),
            Ok(false) => None,
            Err(_) if preset.is_file() => Some(preset),
            Err(e) => return Err(e),
        };
        let mut sup = LlamaServerSupervisor::new(engine.binary.clone(), dir, path, cap, port);
        if let Err(e) = sup.start(&mut self.host, 120) {
            if sup.stop(&mut self.host).is_err() {
                self.supervisor = Some(sup);
            }
            return Err(e);
        }
        self.engine = Some(engine);
        self.supervisor = Some(sup);
        self.last_sweep = now;
        self.last_refit = now;
        Ok(true)
    }
    pub fn shutdown_local_runtime(&mut self) -> Result<(), String> {
        if let Some(s) = self.supervisor.as_mut() {
            s.stop(&mut self.host)?;
        }
        self.supervisor = None;
        self.engine = None;
        Ok(())
    }
    pub fn refresh_local_runtime(&mut self, config: &Value, now: f64) -> Result<bool, String> {
        if self.supervisor.is_none() {
            if state_endpoint(&self.host).is_none() || !stop_recorded_orphan(&mut self.host) {
                return Ok(false);
            }
        } else {
            self.shutdown_local_runtime()?;
        }
        self.ensure_local_runtime(config, true, now)
    }
    pub fn refit_idle_presets(&mut self) -> Result<bool, String> {
        let (Some(s), Some(engine)) = (&mut self.supervisor, &self.engine) else {
            return Ok(false);
        };
        let Some(path) = s
            .preset_path
            .as_ref()
            .filter(|p| p.is_file() && !p.is_symlink())
        else {
            return Ok(false);
        };
        let busy = |h: &mut H| {
            s.models(h, 5)
                .map(|models| {
                    models
                        .values()
                        .any(|v| matches!(v.as_str(), "loaded" | "loading" | "sleeping" | "ready"))
                })
                .unwrap_or(true)
        };
        if busy(&mut self.host) {
            return Ok(false);
        }
        let Some(live) = self.host.launch_budget() else {
            return Ok(false);
        };
        if !budget_changed(s.refit_budget, live) {
            return Ok(false);
        }
        let Some(text) = self
            .host
            .replan(&s.models_dir, s.models_max, &engine.tag, live)
        else {
            return Ok(false);
        };
        if !s.running(&self.host) || busy(&mut self.host) {
            return Ok(false);
        }
        let old = fs::read_to_string(path).map_err(|e| e.to_string())?;
        if old.trim_start_matches('\u{feff}') == text {
            s.refit_budget = Some(live);
            return Ok(false);
        }
        if !self.host.store_presets(path, &text) {
            return Err("preset replacement refused".into());
        }
        if let Err(e) = s.reload_presets(&mut self.host) {
            self.host.store_presets(path, &old);
            return Err(e);
        }
        s.refit_budget = Some(live);
        Ok(true)
    }
    pub fn tick(&mut self, now: f64) -> Result<Vec<String>, String> {
        if !now.is_finite() {
            return Err("invalid clock".into());
        }
        let Some(s) = &mut self.supervisor else {
            return Ok(vec![]);
        };
        s.watch_once(&mut self.host)?;
        let mut unloaded = vec![];
        if now - self.last_sweep >= SWEEP_EVERY_S {
            self.last_sweep = now;
            unloaded = s.sweep_idle(&mut self.host, now);
        }
        if now - self.last_refit >= REFIT_EVERY_S {
            self.last_refit = now;
            self.refit_idle_presets()?;
        }
        Ok(unloaded)
    }
}
impl<H: BootHost> Drop for LocalRuntime<H> {
    fn drop(&mut self) {
        let _ = self.shutdown_local_runtime();
    }
}
crate::native::inputs::fields! {
    @module result_inputs;
    State {
        pid,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        backend => "auto",
        enabled,
        models_max => 4,
        port => 0,
    }
}

crate::native::inputs::required! {
    Query {
        gpu_name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Query {
        gpu_name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_names() {
        assert_eq!(split("模型-00001-of-00010.gguf"), Some(("模型", 1, 10)));
        assert!(split("m-01-of-00010.gguf").is_none());
        assert!(split("m-00001-of-00010.gguf.bak").is_none());
    }
    #[test]
    fn budget_threshold() {
        assert!(!budget_changed(Some((1, None)), (REFIT_STEP_BYTES, None)));
        assert!(budget_changed(Some((0, None)), (REFIT_STEP_BYTES, None)));
        assert!(budget_changed(Some((0, None)), (0, Some(4))));
    }
}
