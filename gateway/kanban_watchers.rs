//! Tick-driven Kanban watchers. Callers own scheduling, lock implementation and delivery.
use super::{
    kanban_watchers_common::{
        auto_decompose_settings, boards, dispatch_enabled, gc_retention_days, Board, SingletonLock,
    },
    kanban_watchers_dispatcher::{DispatchHost, Dispatcher, Settings},
    kanban_watchers_notifier::{collect, Delivery, Failures, Route, Subscription},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::File,
    path::{Path, PathBuf},
};

pub const NOTIFY_INTERVAL: f64 = 5.;
pub const GC_INTERVAL: f64 = 3600.;
pub const HEALTH_WINDOW: u32 = 6;

pub struct Watchers {
    dispatcher: Option<(SingletonLock, Dispatcher)>,
    pub failures: Failures,
    next_dispatch: f64,
    next_notify: f64,
    next_gc: f64,
    bad_ticks: u32,
    last_warning: Option<f64>,
}
pub struct Tick {
    pub candidates: Vec<(String, String)>,
    pub results: Vec<(String, rusqlite::Result<Option<usize>>)>,
    pub warn_stuck: bool,
}
impl Watchers {
    pub fn new(now: f64) -> Self {
        Self {
            dispatcher: None,
            failures: Failures::default(),
            next_dispatch: now + 5.,
            next_notify: now + 5.,
            next_gc: now + 5.,
            bad_ticks: 0,
            last_warning: None,
        }
    }
    pub fn boot(
        &mut self,
        home: &Path,
        config: &Value,
        env: Option<&str>,
        memory_cap: Option<i64>,
        default_failures: i64,
        lock: impl FnOnce(&File) -> std::io::Result<bool>,
    ) -> Result<bool, &'static str> {
        if !dispatch_enabled(config, env) {
            self.stop_dispatch();
            return Ok(false);
        }
        if self.dispatcher.is_some() {
            return Ok(true);
        }
        let settings = Settings::resolve(&config["kanban"], memory_cap, default_failures)?;
        self.dispatcher = Some((
            SingletonLock::acquire(home, lock)?,
            Dispatcher::new(settings),
        ));
        Ok(true)
    }
    pub fn settings(&mut self) -> Option<&mut Settings> {
        self.dispatcher.as_mut().map(|(_, d)| &mut d.settings)
    }
    pub fn stop_dispatch(&mut self) {
        self.dispatcher = None;
        self.bad_ticks = 0;
    }
    pub fn dispatch(
        &mut self,
        list: &[Board],
        now: f64,
        paused: bool,
        review: bool,
        config: Option<&Value>,
        host: &mut impl DispatchHost,
    ) -> Option<Tick> {
        if !now.is_finite() || now < self.next_dispatch {
            return None;
        }
        let (lock, dispatcher) = self.dispatcher.as_mut()?;
        self.next_dispatch = now + dispatcher.settings.interval.max(1.);
        if paused {
            self.bad_ticks = 0;
            return None;
        }
        let (enabled, limit) = auto_decompose_settings(config);
        let candidates = if enabled {
            dispatcher.triage_candidates(list, limit)
        } else {
            vec![]
        };
        let results = dispatcher.tick(lock, list, now, host);
        let spawned = results.iter().any(|(_, r)| matches!(r,Ok(Some(n)) if *n>0));
        self.bad_ticks = if !spawned && dispatcher.ready_nonempty(list, review, host) {
            self.bad_ticks.saturating_add(1)
        } else {
            0
        };
        let warn_stuck =
            self.bad_ticks >= HEALTH_WINDOW && self.last_warning.is_none_or(|t| now - t >= 300.);
        if warn_stuck {
            self.last_warning = Some(now);
        }
        Some(Tick {
            candidates,
            results,
            warn_stuck,
        })
    }
    pub fn notifications(
        &mut self,
        list: &[Board],
        config: &Value,
        now: f64,
        epoch: i64,
        authorize: &dyn Fn(&Board, &Subscription) -> Option<Route>,
    ) -> Vec<(String, rusqlite::Result<Vec<Delivery>>)> {
        if !now.is_finite()
            || now < self.next_notify
            || config["kanban"]["notify_in_gateway"] == false
        {
            return vec![];
        }
        self.next_notify = now + NOTIFY_INTERVAL;
        let days = gc_retention_days(config);
        let cutoff = if now >= self.next_gc {
            self.next_gc = now + GC_INTERVAL;
            (days > 0).then(|| epoch.saturating_sub(days.saturating_mul(86400)))
        } else {
            None
        };
        boards(list)
            .into_iter()
            .map(|board| {
                let result = collect(board, self.dispatcher.is_some(), cutoff, &|sub| {
                    authorize(board, sub)
                });
                (board.slug.clone(), result)
            })
            .collect()
    }
}

#[derive(Default)]
pub struct Artifacts {
    pub images: Vec<PathBuf>,
    pub videos: Vec<PathBuf>,
    pub documents: Vec<PathBuf>,
}
/// Paths from the task result and summary must pass the host file policy.
pub fn artifacts(
    payload: &Value,
    prose_paths: &[PathBuf],
    home: &Path,
    allowed: impl Fn(&Path) -> bool,
) -> Artifacts {
    let staged: Vec<_> = payload["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(PathBuf::from)
        .collect();
    let names: HashSet<_> = staged.iter().filter_map(|p| p.file_name()).collect();
    let mut seen = HashSet::new();
    let mut out = Artifacts::default();
    for p in staged.iter().chain(
        prose_paths
            .iter()
            .filter(|p| p.file_name().is_some_and(|n| !names.contains(n))),
    ) {
        let path = p
            .strip_prefix("~")
            .map(|rest| home.join(rest))
            .unwrap_or_else(|_| p.clone());
        let Ok(path) = path.canonicalize() else {
            continue;
        };
        if !allowed(&path) || !path.is_file() || !seen.insert(path.clone()) {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" => out.images.push(path),
            "mp4" | "mov" | "avi" | "mkv" | "webm" | "3gp" => out.videos.push(path),
            _ => out.documents.push(path),
        }
    }
    out
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_KANBAN_DISPATCH_IN_GATEWAY",
        InputType::Text,
        None,
    )]
};

crate::hermes_cli::config::readers! {
    Cfg {
        kanban => {},
    }
    KanbanCfg {
        notify_in_gateway => true,
        dispatch_in_gateway => true,
    }
}

pub fn matches_video_exts(value: &str) -> bool {
    matches!(value, ".mp4" | ".mov" | ".avi" | ".mkv" | ".webm" | ".3gp")
}

pub const ORDERED_IMAGE_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp"];

pub const GC_INTERVAL_SECONDS: f64 = 3600.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    EventPayload {
        artifacts,
        summary,
    }
}

crate::native::inputs::required! {
    EventPayload {
        artifacts,
        summary,
    }
    Sub {
        chat_id,
        platform,
        task_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        kanban => {},
    }
    KanbanCfg {
        dispatch_in_gateway => true,
        notify_in_gateway => true,
    }
    Sub {
        thread_id || "",
    }
}
