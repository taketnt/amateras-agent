//! Per-conversation bot rate limits, duplicate detection and reply-chain holds.
//! The host supplies monotonic seconds and holds the exclusive mutable borrow during admission.
use crate::utils::booleans::parse_bool_token;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BotLoopGuardSettings {
    pub enabled: bool,
    pub max_events: usize,
    pub window_seconds: f64,
    pub cooldown_seconds: f64,
    pub max_hops: usize,
    pub bot_replies_expect_reply: bool,
}
impl Default for BotLoopGuardSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_events: 20,
            window_seconds: 300.0,
            cooldown_seconds: 600.0,
            max_hops: 4,
            bot_replies_expect_reply: false,
        }
    }
}
fn positive(v: &Value, default: f64) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|x| x.is_finite() && *x > 0.0)
        .unwrap_or(default)
}
fn count(v: &Value, default: usize) -> usize {
    let x = positive(v, 0.0);
    if x >= 1.0 && x.fract() == 0.0 && x < usize::MAX as f64 {
        x as usize
    } else {
        default
    }
}
fn flag(v: &Value, default: bool) -> bool {
    v.as_bool()
        .or_else(|| parse_bool_token(v.as_str().unwrap_or(&v.to_string())))
        .unwrap_or(default)
}
pub fn settings_from_config(config: &Value) -> BotLoopGuardSettings {
    let block = &config["gateway"]["bot_loop_guard"];
    let d = BotLoopGuardSettings::default();
    BotLoopGuardSettings {
        enabled: flag(&block["enabled"], d.enabled),
        max_events: count(&block["max_events"], d.max_events),
        window_seconds: positive(&block["window_seconds"], d.window_seconds),
        cooldown_seconds: positive(&block["cooldown_seconds"], d.cooldown_seconds),
        max_hops: count(&block["max_hops"], d.max_hops),
        bot_replies_expect_reply: flag(
            &block["bot_replies_expect_reply"],
            d.bot_replies_expect_reply,
        ),
    }
}
pub fn load_settings<E>(read: impl FnOnce() -> Result<Value, E>) -> BotLoopGuardSettings {
    read()
        .map(|cfg| settings_from_config(&cfg))
        .unwrap_or_default()
}
pub fn configured_bot_user(platform_config: &Value, user_id: &str) -> bool {
    if user_id.is_empty() {
        return false;
    }
    match &platform_config["extra"]["bot_users"] {
        Value::String(s) => s.split(',').any(|v| v.trim() == user_id),
        Value::Array(a) => a.iter().any(|v| {
            v.as_str().is_some_and(|s| s.trim() == user_id)
                || (v.is_number() && v.to_string().as_str() == user_id)
        }),
        _ => false,
    }
}
#[derive(Default)]
struct Chain {
    asks: HashSet<(String, [u8; 32])>,
    held: bool,
    held_until: Option<f64>,
    hops: usize,
    replied_to: String,
    updated: f64,
}
impl Chain {
    fn holding(&self, now: f64) -> bool {
        self.held && self.held_until.is_none_or(|until| now < until)
    }
}
#[derive(Default)]
pub struct BotLoopGuard {
    pub settings: BotLoopGuardSettings,
    events: HashMap<String, VecDeque<f64>>,
    cooldown_until: HashMap<String, f64>,
    last_sweep: f64,
    chains: HashMap<String, Chain>,
}
pub type Admission = (bool, &'static str);
impl BotLoopGuard {
    pub fn new(settings: BotLoopGuardSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }
    pub fn tracked_conversations(&self) -> usize {
        self.events.len()
    }
    pub fn tracking_chains(&self) -> bool {
        !self.chains.is_empty()
    }
    pub fn blocked(&self, key: &str, now: f64) -> bool {
        self.settings.enabled
            && (!now.is_finite()
                || self
                    .cooldown_until
                    .get(key)
                    .is_some_and(|until| *until > now))
    }
    fn sweep(&mut self, now: f64) {
        let s = self.settings;
        if now - self.last_sweep < s.window_seconds {
            return;
        }
        self.last_sweep = now;
        self.events
            .retain(|_, q| q.back().is_some_and(|t| *t > now - s.window_seconds));
        self.cooldown_until.retain(|_, until| *until > now);
        self.chains
            .retain(|_, c| c.holding(now) || now - c.updated <= s.cooldown_seconds);
    }
    pub fn admit(&mut self, key: &str, now: f64) -> Admission {
        if !self.settings.enabled {
            return (true, "disabled");
        }
        if !now.is_finite() {
            return (false, "invalid_clock");
        }
        self.sweep(now);
        if self.blocked(key, now) {
            return (false, "cooldown");
        }
        let q = self.events.entry(key.into()).or_default();
        while q
            .front()
            .is_some_and(|t| *t <= now - self.settings.window_seconds)
        {
            q.pop_front();
        }
        if q.len() >= self.settings.max_events {
            self.cooldown_until
                .insert(key.into(), now + self.settings.cooldown_seconds);
            q.clear();
            return (false, "tripped");
        }
        q.push_back(now);
        (true, "ok")
    }
    pub fn chain_admit(
        &mut self,
        key: &str,
        sender: &str,
        text: &str,
        is_bot: bool,
        now: f64,
    ) -> Admission {
        let s = self.settings;
        if !s.enabled {
            return (true, "disabled");
        }
        if !now.is_finite() {
            return (false, "invalid_clock");
        }
        self.sweep(now);
        if !is_bot {
            self.chains.remove(key);
            return (true, "human");
        }
        let chain = self.chains.entry(key.into()).or_default();
        if chain.holding(now) {
            return (false, "held");
        }
        if chain.held || now - chain.updated > s.cooldown_seconds {
            *chain = Chain::default();
        }
        chain.updated = now;
        let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let ask: (String, [u8; 32]) = (
            sender.to_string(),
            Sha256::digest(normalized.as_bytes()).into(),
        );
        if chain.asks.contains(&ask) {
            return (false, "duplicate");
        }
        if !s.bot_replies_expect_reply && chain.replied_to == sender {
            return (false, "reply_to_reply");
        }
        if chain.hops >= s.max_hops {
            return (false, "max_hops");
        }
        chain.hops += 1;
        chain.asks.insert(ask);
        (true, "ok")
    }
    pub fn note_reply(&mut self, key: &str, recipient: &str) {
        if self.settings.enabled {
            if let Some(chain) = self.chains.get_mut(key) {
                chain.replied_to = recipient.into();
            }
        }
    }
    pub fn hold(&mut self, key: &str, seconds: Option<f64>, now: f64) {
        if !self.settings.enabled {
            return;
        }
        let chain = self.chains.entry(key.into()).or_default();
        chain.held = true;
        chain.held_until = seconds.map(|s| now + s).filter(|x| x.is_finite());
        chain.updated = now;
    }
    pub fn release(&mut self, key: &str) {
        if self.chains.get(key).is_some_and(|c| c.held) {
            self.chains.remove(key);
        }
    }
    pub fn settle_turn(&mut self, key: &str, result: &Value, now: f64, wall_epoch: f64) {
        if !self.settings.enabled {
            return;
        }
        if result["completed"] == true && result["failed"] != true && result["interrupted"] != true
        {
            self.release(key);
        } else if matches!(
            result["failure_reason"].as_str(),
            Some("auth" | "auth_permanent" | "billing" | "billing_unverified")
        ) && result["failure_retryable"] != true
        {
            match result["failure_resets_at"].as_f64() {
                Some(until) if until > wall_epoch => self.hold(key, Some(until - wall_epoch), now),
                None => self.hold(key, None, now),
                _ => {}
            }
        }
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        gateway_bot_loop_guard ["gateway", "bot_loop_guard"],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BotLoopGuardSettings {
        enabled => true,
        max_events => 20,
        window_seconds => 300.0,
        cooldown_seconds => 600.0,
        max_hops => 4,
        bot_replies_expect_reply => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        bot_replies_expect_reply,
        cooldown_seconds,
        enabled,
        max_events,
        max_hops,
        window_seconds,
    }
    Result {
        completed,
        failed,
        failure_reason,
        failure_resets_at,
        failure_retryable,
        interrupted,
    }
}

crate::native::inputs::checks! {
    Result {
        completed_is_true ["completed"] eq => true,
        failure_retryable_is_not_true ["failure_retryable"] ne => true,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
    }
}
