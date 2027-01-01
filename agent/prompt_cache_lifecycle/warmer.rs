//! Passive accounting for observations supplied by the host. No worker, timer, credentials or model client.
use super::{
    edge::{EdgeDecision, EdgeFacts, Spent},
    in_flight::ttl_seconds,
    replay::{has_cache_markers, is_replayable, WARMABLE_API_MODES},
};
use serde_json::{json, Value};
pub const WARM_BUDGET: u8 = 3;
pub const REAL_MISSES_TO_STOP: u8 = 2;
pub const ANY_MISSES_TO_STOP: u8 = 3;
pub const WARM_REQUEST_TIMEOUT_S: f64 = 60.0;
pub fn cache_warming_delay_s(ttl: f64) -> Option<f64> {
    (ttl.is_finite() && ttl > 10.0).then(|| (ttl * 5.0 / 6.0).min(ttl - 10.0).max(1.0))
}
pub fn guaranteed_window(tier: &str, end: f64, now: f64, certain: bool) -> Option<(f64, f64)> {
    if !certain || !end.is_finite() || !now.is_finite() || end <= now {
        return None;
    }
    Some((end, ttl_seconds(tier)?))
}
pub fn learned_window(window: (f64, f64), rule: Option<&str>) -> Option<(f64, f64)> {
    let Some(rule) = rule else {
        return Some(window);
    };
    let limit = rule.strip_prefix("lifetime:")?.parse::<f64>().ok()?;
    if !limit.is_finite() || limit <= 0.0 {
        return None;
    }
    let life = limit.min(window.1);
    Some((window.0 - (window.1 - life), life))
}
pub fn refusal(
    api: &Value,
    mode: &str,
    enabled: bool,
    interrupt: bool,
    adaptive: bool,
) -> Option<&'static str> {
    if !WARMABLE_API_MODES.contains(&mode) {
        return Some("unsupported API mode");
    }
    if !enabled {
        return Some("prompt caching disabled");
    }
    if interrupt {
        return Some("turn interrupted");
    }
    if api.get("_moa_prepared_request").is_some() {
        return Some("aggregate request");
    }
    if mode == "anthropic_messages" && !has_cache_markers(api) {
        return Some("request carries no cache markers");
    }
    if !is_replayable(api, adaptive) {
        return Some("request cannot be replayed safely");
    }
    None
}
#[derive(Default)]
pub struct PromptCacheWarmer {
    turn: Option<u64>,
    route: String,
    observations: u8,
    real_misses: u8,
    misses: u8,
    disabled: bool,
    spent: Option<Spent>,
    compacted: bool,
    offloaded: bool,
}
impl PromptCacheWarmer {
    pub fn begin_turn(&mut self, turn: u64, route_digest: &str) -> bool {
        if self.turn.is_some_and(|t| turn < t) {
            return false;
        }
        if self.route != route_digest {
            *self = Self::default();
            self.route = route_digest.into();
        }
        if self.turn != Some(turn) {
            self.turn = Some(turn);
            self.observations = 0;
            self.spent = None;
            self.compacted = false;
            self.offloaded = false;
        }
        true
    }
    pub fn observe(
        &mut self,
        turn: u64,
        route_digest: &str,
        miss: bool,
        switched: bool,
        read: u64,
        stable: u64,
    ) -> bool {
        if self.turn != Some(turn)
            || self.route != route_digest
            || self.disabled
            || self.observations >= WARM_BUDGET
        {
            return false;
        }
        self.observations += 1;
        if miss {
            let partial = stable > 0 && read >= stable.div_ceil(2);
            if !switched && !partial {
                self.real_misses = self.real_misses.saturating_add(1);
            }
            self.misses = self.misses.saturating_add(1);
            self.disabled =
                self.real_misses >= REAL_MISSES_TO_STOP || self.misses >= ANY_MISSES_TO_STOP;
        } else {
            self.real_misses = 0;
            self.misses = 0;
        }
        true
    }
    pub fn mark_spent(&mut self, turn: u64, end: f64, tier_s: f64, witness: u64) -> bool {
        if self.turn != Some(turn) || !end.is_finite() || self.compacted {
            return false;
        }
        let Some(delay) = cache_warming_delay_s(tier_s) else {
            return false;
        };
        self.spent = Some(Spent {
            due_at: end - (tier_s - delay),
            tier_s,
            witness,
        });
        true
    }
    pub fn edge_decision(&self, facts: &EdgeFacts, releasing: bool, now: f64) -> EdgeDecision {
        let compact = facts.compaction_reason(self.spent, self.compacted, releasing, now);
        let offload = if compact == "due" {
            "compaction_due"
        } else {
            facts.offload_reason(self.offloaded, false)
        };
        let action = if compact == "due" {
            Some("compact")
        } else if offload == "due" {
            Some("offload")
        } else {
            None
        };
        EdgeDecision {
            action,
            compact,
            offload,
        }
    }
    pub fn record_edge_action(&mut self, turn: u64, action: &str) -> bool {
        if self.turn != Some(turn) {
            return false;
        }
        match action {
            "compact" if !self.compacted => {
                self.compacted = true;
                self.spent = None;
            }
            "offload" if !self.offloaded => self.offloaded = true,
            _ => return false,
        }
        true
    }
    pub fn status(&self) -> Value {
        json!({"state":"inactive","reason":if self.disabled{"keep-alive missed"}else{"automatic inference disabled"},
            "observations":self.observations,"misses":self.misses,"real_misses":self.real_misses})
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Budget {
        turn: serde_json::Value,
        used: i64 => 0,
        spent_usd: f64 => 0.0,
        last_warm_usd: f64 => 0.0,
        ended: bool => false,
    }
}

crate::native::inputs::fields! {
    ApiKwargs {
        messages || [],
        system || [],
        tools || [],
    }
}

pub const MISSED_ROUTES_MAX: usize = 1000;

crate::native::inputs::selectors! {
    @module membership;
    ApiKwargs {
        moa_prepared_request ["_moa_prepared_request"],
    }
}

crate::native::inputs::edits! {
    Kwargs {
        pop_stream remove ["stream"] => null,
        pop_timeout remove ["timeout"] => null,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_max_tokens ["max_tokens"] => 1,
    }
}
