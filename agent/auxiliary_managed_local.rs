//! Per-supervisor state cache. Negative lookups share the 15-second TTL.
use super::auxiliary_openai_url::{loopback, parse_endpoint};
use serde_json::Value;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub const MANAGED_LOCAL_STATE_TTL: Duration = Duration::from_secs(15);

pub struct ManagedLocal {
    path: PathBuf,
    cached: Option<(Instant, String)>,
}
impl ManagedLocal {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            cached: None,
        }
    }

    pub fn managed_local_netloc(&mut self) -> &str {
        let now = Instant::now();
        if self
            .cached
            .as_ref()
            .is_none_or(|(t, _)| now.duration_since(*t) >= MANAGED_LOCAL_STATE_TTL)
        {
            let netloc = std::fs::read_to_string(&self.path)
                .ok()
                .and_then(|raw| {
                    serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok()
                })
                .and_then(|state| {
                    let p = parse_endpoint(state["base_url"].as_str()?)?;
                    loopback(&p.host).then_some(p.netloc)
                })
                .unwrap_or_default();
            self.cached = Some((now, netloc));
        }
        self.cached.as_ref().map_or("", |(_, s)| s.as_str())
    }

    pub fn is_managed_local_endpoint(&mut self, base_url: &str) -> bool {
        parse_endpoint(base_url).is_some_and(|p| p.netloc == self.managed_local_netloc())
    }
}

pub const MANAGED_LOCAL_STATE_TTL_S: f64 = 15.0;
