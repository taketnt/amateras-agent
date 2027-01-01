//! Retain learned constraints on the primary route across a temporary fallback.
use super::backend_identity::BackendIdentity;
use std::collections::BTreeSet;
#[derive(Clone, Default)]
pub struct Verdicts {
    pub rejected: BTreeSet<String>,
    pub reasoning_levels: Vec<String>,
    pub disable_streaming: bool,
    pub replay: Option<bool>,
}
pub struct Visits {
    pub current: BackendIdentity,
    pub verdicts: Verdicts,
    primary: Option<(BackendIdentity, Verdicts)>,
    visit: u64,
    failures: u32,
    seed: bool,
}
pub fn streaming_disabled(options: &serde_json::Value) -> bool {
    options["_disable_streaming"] == true
        || options["_disable_streaming_seed"] == true
        || streaming_off(&options["config"]["model"]["streaming"])
}
pub fn streaming_off(raw: &serde_json::Value) -> bool {
    raw == false
        || raw == 0
        || raw.as_str().is_some_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "no" | "false" | "off" | "0"
            )
        })
}
impl Visits {
    pub fn new(route: BackendIdentity, disable_streaming: bool) -> Self {
        Self {
            current: route,
            verdicts: Verdicts {
                disable_streaming,
                ..Default::default()
            },
            primary: None,
            visit: 0,
            failures: 0,
            seed: disable_streaming,
        }
    }
    pub fn visit(&self) -> u64 {
        self.visit
    }
    pub fn failed(&mut self) -> u32 {
        self.failures = self.failures.saturating_add(1);
        self.failures
    }
    pub fn switch(&mut self, next: BackendIdentity, fallback: bool) {
        if next == self.current {
            return;
        }
        if fallback && self.primary.is_none() {
            self.primary = Some((self.current.clone(), self.verdicts.clone()))
        }
        self.verdicts = if fallback {
            None
        } else {
            self.primary
                .take()
                .filter(|(id, _)| *id == next)
                .map(|(_, v)| v)
        }
        .unwrap_or_else(|| Verdicts {
            disable_streaming: self.seed,
            ..Default::default()
        });
        self.current = next;
        self.visit = self.visit.saturating_add(1);
        self.failures = 0
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Saved {
        base_url,
        values || {},
    }
}
