//! Estimate pressure and reconcile host-authorized compaction. No summarizer is started.
use super::run::{hygiene_cooldown_for_failure, HYGIENE_TURNHOLD_RETRY_SECONDS};
pub use super::run_turn::hygiene_no_commit_reason;
use super::run_turn::HygieneFailure;
use super::{run_turn::bound_model_input_without_hygiene, session_state::SessionState};
use crate::persistence::sqlite::authority::coordination::SQLiteCoordinationRepository;
use crate::persistence::{conversation::messages::MessageRepository, core::identity::SessionId};
use serde_json::Value;
#[derive(Clone)]
pub struct HygieneSettings {
    pub model: String,
    pub provider: String,
    pub context_length: Option<usize>,
    pub threshold_pct: f64,
    pub enabled: bool,
    pub hard_limit: usize,
    pub timeout: f64,
    pub ceiling: f64,
    pub max_hold: f64,
    pub custom_hold: bool,
    pub cooldown: f64,
}
impl Default for HygieneSettings {
    fn default() -> Self {
        Self {
            model: "anthropic/claude-sonnet-4.6".into(),
            provider: String::new(),
            context_length: None,
            threshold_pct: 0.85,
            enabled: true,
            hard_limit: 5000,
            timeout: 30.0,
            ceiling: 600.0,
            max_hold: 10.0,
            custom_hold: false,
            cooldown: 300.0,
        }
    }
}
fn size(v: &Value) -> Option<usize> {
    v.as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
}
pub fn hygiene_settings(config: &Value) -> HygieneSettings {
    let mut hs = HygieneSettings::default();
    let model = &config["model"];
    let view = config_inputs::ModelCfg(model);
    if let Some(m) = model
        .as_str()
        .or_else(|| view.default().as_str().filter(|v| !v.is_empty()))
        .or_else(|| view.model().as_str())
        .filter(|s| !s.is_empty())
    {
        hs.model = m.into()
    }
    hs.provider = view.provider().as_str().unwrap_or_default().into();
    hs.context_length = size(view.context_length());
    let c = &config["compression"];
    {
        let raw = config_inputs::CompCfg(c).enabled();
        hs.enabled = matches!(
            raw.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| raw.to_string())
                .to_ascii_lowercase()
                .as_str(),
            "1" | "true" | "yes"
        )
    }
    let knob = |name: &str, default: f64, zero: bool| {
        c[name]
            .as_f64()
            .or_else(|| c[name].as_str()?.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite() && (*n > 0.0 || (zero && *n == 0.0)))
            .unwrap_or(default)
    };
    hs.hard_limit = size(&c["hygiene_hard_message_limit"]).unwrap_or(hs.hard_limit);
    hs.timeout = knob("hygiene_timeout_seconds", hs.timeout, false);
    hs.ceiling = knob("hygiene_total_ceiling_seconds", hs.ceiling, false).max(hs.timeout);
    hs.max_hold = knob("hygiene_max_turn_hold_seconds", hs.max_hold, false);
    hs.custom_hold = c.get("hygiene_max_turn_hold_seconds").is_some();
    hs.cooldown = knob("hygiene_failure_cooldown_seconds", hs.cooldown, true);
    hs
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressionState {
    Idle,
    Active,
    Unknown,
}
#[derive(Clone, Copy)]
pub struct HygienePlan {
    pub needs_compress: bool,
    pub approx_tokens: usize,
    pub msg_count: usize,
    pub warn_token_threshold: usize,
    pub compress_threshold: usize,
    pub state: CompressionState,
}
pub fn cooldown_active(repo: &impl MessageRepository, sid: &str, now: f64) -> bool {
    match repo.read_compression_cooldown(SessionId(sid.into()), now) {
        Ok(row) => row.is_some_and(|r| r.until > now),
        Err(_) => true,
    }
}
pub fn hygiene_plan(
    hs: &HygieneSettings,
    history: &[Value],
    context_length: usize,
    last_prompt_tokens: usize,
    estimate: impl FnOnce(&[Value]) -> usize,
    cooldown: bool,
    state: CompressionState,
) -> HygienePlan {
    let len = hs.context_length.unwrap_or(context_length);
    let threshold = (len as f64 * hs.threshold_pct) as usize;
    let approx = if last_prompt_tokens > 0 {
        last_prompt_tokens
    } else {
        estimate(history)
    };
    HygienePlan {
        needs_compress: hs.enabled
            && history.len() >= 4
            && !cooldown
            && state == CompressionState::Idle
            && ((len > 0 && approx >= threshold) || history.len() >= hs.hard_limit),
        approx_tokens: approx,
        msg_count: history.len(),
        warn_token_threshold: (len as f64 * 0.95) as usize,
        compress_threshold: threshold,
        state,
    }
}
pub fn fits_snapshot(
    hs: &HygieneSettings,
    plan: &HygienePlan,
    event: &Value,
    fresh_tokens: usize,
    reserve: usize,
) -> bool {
    if hs.custom_hold
        || !hs.enabled
        || plan.msg_count > hs.hard_limit
        || event["media_urls"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    {
        return false;
    }
    let Some(text) = event["text"].as_str() else {
        return false;
    };
    let sum = fresh_tokens
        .max(plan.approx_tokens)
        .saturating_add(text.len())
        .saturating_add(reserve);
    sum > 0 && sum < plan.warn_token_threshold
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WaitDecision {
    Timeout,
    HoldExceeded,
    Wait(f64),
}
pub fn wait_for_summary(
    hs: &HygieneSettings,
    elapsed: f64,
    idle: f64,
    cancelled: bool,
) -> WaitDecision {
    if cancelled || !elapsed.is_finite() || !idle.is_finite() {
        return WaitDecision::Timeout;
    }
    if elapsed >= hs.max_hold {
        return WaitDecision::HoldExceeded;
    }
    if elapsed >= hs.ceiling || idle >= hs.timeout {
        return WaitDecision::Timeout;
    }
    WaitDecision::Wait(
        (hs.timeout - idle)
            .min(hs.ceiling - elapsed)
            .min(hs.max_hold - elapsed)
            .clamp(0.005, 0.25),
    )
}
pub struct Detached<'a> {
    pub session_id: &'a str,
    pub route_id: &'a str,
    pub holder: &'a str,
    pub active: bool,
    pub reserve: usize,
}
pub struct Snapshot<'a> {
    pub session_id: &'a str,
    pub route_id: &'a str,
    pub session_key: &'a str,
    pub quick_key: &'a str,
    pub fresh_tokens: usize,
    pub confirmed_holder: Option<&'a str>,
    pub reloaded: bool,
}
pub enum HygieneAction {
    Ready(Vec<Value>),
    Defer { holder: String, history: Vec<Value> },
    Reload,
    Hold,
    RequestCompression,
}
pub fn run_session_hygiene(
    hs: &HygieneSettings,
    plan: &HygienePlan,
    history: &[Value],
    event: &Value,
    snapshot: &Snapshot<'_>,
    pending: Option<&Detached<'_>>,
) -> HygieneAction {
    if let Some(job) = pending {
        let same = job.session_id == snapshot.session_id
            && job.route_id == snapshot.route_id
            && snapshot.session_key == snapshot.quick_key;
        let confirmed = same
            && job.active
            && !job.holder.is_empty()
            && snapshot.confirmed_holder == Some(job.holder);
        if confirmed
            && history.len() >= 4
            && fits_snapshot(hs, plan, event, snapshot.fresh_tokens, job.reserve)
        {
            return HygieneAction::Defer {
                holder: job.holder.into(),
                history: history.to_vec(),
            };
        }
        if !snapshot.reloaded {
            return HygieneAction::Reload;
        }
        if plan.state != CompressionState::Idle {
            if history.len() > hs.hard_limit {
                return HygieneAction::Hold;
            }
            if confirmed {
                return HygieneAction::Defer {
                    holder: job.holder.into(),
                    history: history.to_vec(),
                };
            }
        }
    }
    if history.len() < 4 {
        return HygieneAction::Ready(history.to_vec());
    }
    if plan.needs_compress
        && history
            .iter()
            .filter(|m| matches!(m["role"].as_str(), Some("user" | "assistant" | "tool")))
            .take(4)
            .count()
            == 4
    {
        return HygieneAction::RequestCompression;
    }
    HygieneAction::Ready(bound_model_input_without_hygiene(history, hs.hard_limit))
}
pub fn record_failure_cooldown<R: MessageRepository>(
    repo: &R,
    state: &mut SessionState,
    sid: &str,
    now: f64,
    hs: &HygieneSettings,
    redacted_reason: Option<String>,
) -> Result<f64, R::Error> {
    let streak = state.persistent.next_hygiene_failure();
    let seconds = hygiene_cooldown_for_failure(streak, hs.cooldown);
    repo.record_compression_cooldown(SessionId(sid.into()), now + seconds, redacted_reason)?;
    state.persistent.hygiene_failure_streak = streak;
    Ok(seconds)
}
pub struct Commit {
    pub generation: u64,
    pub sid: String,
    pub rotated: bool,
    pub in_place: bool,
    pub aborted: bool,
    pub committed: bool,
    pub history: Vec<Value>,
    pub tokens: usize,
}
/// Adopt only a durable rewrite whose session and generation still own the turn.
pub fn adopt_transcript<R: MessageRepository>(
    repo: &R,
    state: &mut SessionState,
    current_sid: &str,
    plan: &HygienePlan,
    commit: Commit,
) -> Result<Option<Vec<Value>>, R::Error> {
    if !commit.admissible(state, current_sid) {
        return Ok(None);
    }
    if commit.made_progress(plan) {
        repo.clear_compression_cooldown(SessionId(current_sid.into()))?;
        state.persistent.hygiene_failure_streak = 0;
    }
    Ok(Some(commit.history))
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        default,
        model,
        context_length,
        provider,
        base_url,
    }
    CompCfg {
        enabled => true,
    }
    HygCompCfg {
        codex_app_server_auto => "native",
    }
}

impl Commit {
    fn admissible(&self, state: &SessionState, sid: &str) -> bool {
        state.persistent.owns_hygiene_attempt(self.generation)
            && self.sid == sid
            && !self.aborted
            && self.committed
            && (self.rotated || self.in_place)
    }
    pub fn made_progress(&self, plan: &HygienePlan) -> bool {
        self.committed
            && !self.aborted
            && (self.rotated || self.in_place)
            && crate::agent::turn_context::compression_made_progress(
                plan.msg_count,
                self.history.len(),
                plan.approx_tokens,
                self.tokens,
            )
    }
}

/// A handle bound to one admitted turn. It never starts a summarizer or publishes a transcript.
pub struct HygieneSession<'a> {
    pub(crate) store: &'a SQLiteCoordinationRepository,
    pub(crate) key: &'a str,
    pub(crate) sid: &'a str,
    pub(crate) generation: u64,
    pub settings: HygieneSettings,
}
impl HygieneSession<'_> {
    /// If the host's bounded lock probe failed, an unknown lock cannot authorize another compressor.
    pub fn plan(
        &self,
        history: &[Value],
        window: usize,
        last_tokens: usize,
        estimate: impl FnOnce(&[Value]) -> usize,
        now: f64,
        lock: Option<bool>,
    ) -> HygienePlan {
        let cooldown = !now.is_finite()
            || match self.store.hygiene_cooldown(self.sid) {
                Ok(Some(row)) => row.until.is_some_and(|until| until > now),
                _ => true,
            };
        hygiene_plan(
            &self.settings,
            history,
            window,
            last_tokens,
            estimate,
            cooldown,
            lock.into(),
        )
    }
    pub fn record_failure(
        &self,
        state: &mut SessionState,
        now: f64,
        failure: HygieneFailure,
    ) -> Result<Option<f64>, String> {
        if !state.persistent.owns_hygiene_attempt(self.generation) {
            return Ok(None);
        }
        if !now.is_finite() {
            return Err("invalid session hygiene clock".into());
        }
        if failure == HygieneFailure::HoldExpired {
            self.store.defer_hygiene(
                self.sid,
                now + HYGIENE_TURNHOLD_RETRY_SECONDS,
                failure.reason(),
            )?;
            return Ok(Some(HYGIENE_TURNHOLD_RETRY_SECONDS));
        }
        let base = self.settings.cooldown;
        if base < 0. || !base.is_finite() {
            return Ok(None);
        }
        let streak = self.store.record_hygiene_failure(
            self.key,
            self.sid,
            |n| now + hygiene_cooldown_for_failure(n, base),
            failure.reason(),
        )?;
        state.persistent.hygiene_failure_streak = streak;
        Ok(Some(hygiene_cooldown_for_failure(streak, base)))
    }
    /// Called after the host confirms durable commit. A stale result cannot clear another turn's backoff.
    pub fn adopt(
        &self,
        state: &mut SessionState,
        plan: &HygienePlan,
        commit: Commit,
    ) -> Result<Option<Vec<Value>>, String> {
        if commit.generation != self.generation || !commit.admissible(state, self.sid) {
            return Ok(None);
        }
        if commit.made_progress(plan) {
            self.store.clear_hygiene_failure(self.key, self.sid)?;
            state.persistent.hygiene_failure_streak = 0;
        }
        Ok(Some(commit.history))
    }
}
impl From<Option<bool>> for CompressionState {
    fn from(active: Option<bool>) -> Self {
        match active {
            Some(true) => Self::Active,
            Some(false) => Self::Idle,
            None => Self::Unknown,
        }
    }
}
impl WaitDecision {
    pub fn failure(
        self,
        elapsed: f64,
        hs: &HygieneSettings,
        cancelled: bool,
    ) -> Option<HygieneFailure> {
        match self {
            Self::Wait(_) => None,
            Self::HoldExceeded => Some(HygieneFailure::HoldExpired),
            Self::Timeout if cancelled => Some(HygieneFailure::CommitCancelled),
            Self::Timeout if elapsed >= hs.ceiling => Some(HygieneFailure::TotalCeiling),
            Self::Timeout => Some(HygieneFailure::IdleTimeout),
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        compression => {},
        model => {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    HygRuntime {
        api_mode || "",
        base_url,
        provider,
    }
    ModelCfg {
        base_url || null,
        provider || null,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        hygiene_max_turn_hold_seconds ["hygiene_max_turn_hold_seconds"],
    }
}
