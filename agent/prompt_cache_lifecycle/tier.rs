//! Session-local adaptive TTL preferences. The host owns one history per profile.
use std::collections::VecDeque;
pub const START_TIER: &str = "5m";
pub const UPGRADED_TIER: &str = "1h";
pub const UPGRADE_AFTER_SECONDS: f64 = 300.0;
#[derive(Default)]
pub struct TierHistory(VecDeque<String>);
impl TierHistory {
    fn remember(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        self.0.retain(|s| s != id);
        self.0.push_back(id.into());
        if self.0.len() > 1000 {
            self.0.pop_front();
        }
    }
    pub fn upgraded(&self, id: &str) -> bool {
        !id.is_empty() && self.0.iter().any(|s| s == id)
    }
    pub fn carry_cache_tier(&mut self, old: &str, new: &str) {
        if self.upgraded(old) {
            self.remember(new);
        }
    }
}
#[derive(Default)]
pub struct Touch {
    pub refreshed_at: Option<f64>,
    pub in_flight: Option<f64>,
    pub certainly_warm: bool,
    pub edge_compacted: bool,
    pub reason: String,
    pub requested_ttl: String,
}
impl Touch {
    pub fn paused_past_start_window(&self, now: f64) -> bool {
        let Some(last) = self.refreshed_at.filter(|t| t.is_finite()) else {
            return false;
        };
        if self.edge_compacted && matches!(self.reason.as_str(), "compacted" | "session_rotated") {
            return true;
        }
        !self.certainly_warm
            && now.is_finite()
            && now - last.max(self.in_flight.unwrap_or(0.0)) >= UPGRADE_AFTER_SECONDS
    }
}
pub struct AdaptiveTier {
    adaptive: bool,
    pub tier: String,
    pub auto: bool,
}
impl AdaptiveTier {
    pub fn new(resolved: &str, auto: bool) -> Self {
        let adaptive = resolved == UPGRADED_TIER;
        Self {
            adaptive,
            auto,
            tier: if adaptive { START_TIER } else { resolved }.to_owned(),
        }
    }
    pub fn tier_pending(&self) -> bool {
        self.adaptive && self.tier == START_TIER
    }
    pub fn reset_cache_tier(&mut self) {
        if self.adaptive {
            self.tier = START_TIER.into();
        }
    }
    pub fn maybe_upgrade_cache_tier(
        &mut self,
        session: &str,
        history: &mut TierHistory,
        touch: &Touch,
        human_paced: bool,
        now: f64,
    ) -> bool {
        if !self.auto || !self.adaptive {
            return false;
        }
        if self.tier == UPGRADED_TIER {
            return true;
        }
        if !human_paced
            || !(history.upgraded(session)
                || touch.requested_ttl == UPGRADED_TIER
                || touch.paused_past_start_window(now))
        {
            return false;
        }
        self.tier = UPGRADED_TIER.into();
        history.remember(session);
        true
    }
}

pub const UPGRADED_MAX: usize = 1000;
