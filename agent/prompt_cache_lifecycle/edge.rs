//! Advisory decisions only. The cache edge never starts a compaction or other inference.
pub const COMPACT_CONTEXT_FRACTION: f64 = 0.5;
pub const CHECK_INTERVAL_SECONDS: f64 = 30.0;
pub const TRIGGER: &str = "cache_expiry";
pub fn human_paced(
    source: &str,
    delegate_depth: usize,
    side_agent: bool,
    skip: bool,
    finite: bool,
) -> bool {
    delegate_depth == 0
        && !side_agent
        && !skip
        && !finite
        && !matches!(
            source,
            "subagent"
                | "cron"
                | "oneshot"
                | "webhook"
                | "kanban"
                | "api"
                | "api_server"
                | "tool"
                | "batch"
                | "curator"
                | "a2a"
                | "msgraph_webhook"
                | "gateway_hygiene"
        )
}
#[derive(Default)]
pub struct EdgeFacts {
    pub enabled: bool,
    pub codex_app_server: bool,
    pub human_paced: bool,
    pub threshold: u64,
    pub context_tokens: u64,
    pub compressor_present: bool,
    pub awaiting_usage: bool,
    pub cooldown: bool,
    pub window_proven: bool,
    pub witness: u64,
    pub rough_tokens: u64,
    pub baseline: u64,
    pub summary_target_ratio: f64,
    pub cold: bool,
}
#[derive(Clone, Copy)]
pub struct Spent {
    pub due_at: f64,
    pub tier_s: f64,
    pub witness: u64,
}
#[derive(Debug, PartialEq, Eq)]
pub struct EdgeDecision {
    pub action: Option<&'static str>,
    pub compact: &'static str,
    pub offload: &'static str,
}
pub fn compaction_baseline(previous: u64, through_summary: Option<u64>, tail: u64) -> u64 {
    if previous > 0 {
        previous
    } else {
        through_summary.map_or(0, |n| n.saturating_add(tail))
    }
}
impl EdgeFacts {
    pub fn compaction_reason(
        &self,
        spent: Option<Spent>,
        compacted: bool,
        releasing: bool,
        now: f64,
    ) -> &'static str {
        let Some(s) = spent else {
            return if compacted {
                "compacted_this_stretch"
            } else {
                "budget_not_spent"
            };
        };
        if !self.enabled {
            return "disabled";
        }
        if self.codex_app_server {
            return "codex_app_server";
        }
        if !self.human_paced {
            return "machine_paced";
        }
        if self.threshold == 0 || self.context_tokens < self.threshold.div_ceil(2) {
            return "small_context";
        }
        if !self.compressor_present {
            return "no_compressor";
        }
        if self.awaiting_usage {
            return "awaiting_usage";
        }
        if self.cooldown {
            return "cooldown";
        }
        if !now.is_finite() || !s.due_at.is_finite() || (!releasing && now < s.due_at) {
            return "not_yet";
        }
        if !self.window_proven {
            return "window_not_proven";
        }
        if s.witness != self.witness {
            return "context_changed";
        }
        let floor = (self.threshold as f64 * self.summary_target_ratio) as u64;
        if self.baseline > 0 && self.rough_tokens <= self.baseline.saturating_add(floor) {
            return "no_growth";
        }
        "due"
    }
    pub fn offload_reason(&self, offloaded: bool, active: bool) -> &'static str {
        if offloaded {
            "offloaded_this_stretch"
        } else if active {
            "still_warming"
        } else if !self.enabled {
            "disabled"
        } else if self.cold {
            "due"
        } else {
            "not_cold"
        }
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Spent {
        due_at,
        tier_s,
        witness,
    }
}
