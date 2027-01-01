//! Failure cooldowns use monotonic time locally and wall time across restarts.
use super::compaction::summary::is_hygiene_preagent_only_cooldown;

pub const SUMMARY_FAILURE_COOLDOWN_SECONDS: f64 = 600.;
#[derive(Clone, Copy)]
pub struct Clock {
    pub wall: f64,
    pub mono: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Cooldown {
    pub until: f64,
    pub error: Option<String>,
}

pub trait CooldownStore {
    type Error;
    fn read(&mut self, session: &str, now: f64) -> Result<Option<Cooldown>, Self::Error>;
    fn record(&mut self, session: &str, row: Cooldown) -> Result<(), Self::Error>;
    fn clear(&mut self, session: &str) -> Result<(), Self::Error>;
}

#[derive(Default)]
pub struct ContextCompressor {
    session: String,
    deadline: f64,
    pub last_summary_error: Option<String>,
    pub persist_failed: bool,
    pub authoritative: Option<bool>,
    pub timeout_failures: usize,
    pub truncation_failures: usize,
}
impl ContextCompressor {
    pub fn new(session: impl Into<String>) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }
    pub fn get_active_compression_failure_cooldown<S: CooldownStore>(
        &mut self,
        now: Clock,
        refresh: bool,
        store: Option<&mut S>,
    ) -> Option<Cooldown> {
        if refresh {
            self.authoritative = None;
        }
        let remaining = self.deadline - now.mono;
        let local = (remaining > 0.).then(|| Cooldown {
            until: now.wall + remaining,
            error: self.last_summary_error.clone(),
        });
        if (!refresh && local.is_some()) || self.session.is_empty() {
            return local;
        }
        let Some(store) = store else {
            return local;
        };
        let Ok(row) = store.read(&self.session, now.wall) else {
            if refresh {
                self.authoritative = Some(false);
            }
            return local;
        };
        if refresh {
            self.authoritative = Some(true);
        }
        let Some(row) = row.filter(|r| r.until > now.wall) else {
            if refresh {
                if self.persist_failed && local.is_some() {
                    return local;
                }
                self.deadline = 0.;
                self.last_summary_error = None;
            }
            return None;
        };
        if is_hygiene_preagent_only_cooldown(row.error.as_deref()) {
            self.deadline = 0.;
            self.last_summary_error = None;
            return None;
        }
        self.deadline = now.mono + (row.until - now.wall);
        self.last_summary_error = row.error.clone();
        self.persist_failed = false;
        Some(row)
    }
    pub fn record_compression_failure_cooldown<S: CooldownStore>(
        &mut self,
        now: Clock,
        duration: f64,
        error: Option<String>,
        store: Option<&mut S>,
    ) {
        self.deadline = self.deadline.max(now.mono + duration);
        self.last_summary_error = error.clone();
        if let Some(store) = store.filter(|_| !self.session.is_empty()) {
            self.persist_failed = store
                .record(
                    &self.session,
                    Cooldown {
                        until: now.wall + (self.deadline - now.mono).max(0.),
                        error,
                    },
                )
                .is_err();
        }
    }
    pub fn clear_compression_failure_cooldown<S: CooldownStore>(
        &mut self,
        cancelled: bool,
        store: Option<&mut S>,
    ) {
        if cancelled {
            return;
        }
        self.deadline = 0.;
        self.last_summary_error = None;
        self.persist_failed = false;
        self.timeout_failures = 0;
        self.truncation_failures = 0;
        if let Some(store) = store.filter(|_| !self.session.is_empty()) {
            let _ = store.clear(&self.session);
        }
    }
}

use super::compaction::{
    assembly::{last_template_visible_role, template_visible_role},
    attempt::{append_text_to_content, compress_window},
    cut_plan::is_real_user_turn,
    policy::CompactionPolicy,
    row_kinds::HANDOFF_PREFIXES,
    session::{rough_tokens, EngineAdapter, EngineResult},
    skills::{collect_ghosted_skill_names, reinject_pruned_skill_markers},
    summary::{
        build_static_fallback_summary, generate_summary, SummaryBackend, SummaryOptions,
        SummaryState,
    },
    transcript_anchors::ensure_compressed_has_user_turn,
};
use super::message_metadata::{data_use_requirement, stamp_data_use};
use serde_json::{json, Value};

/// A backend is provided by the host. Nothing is discovered from the environment.
pub struct SummaryEngine<'a> {
    pub policy: CompactionPolicy,
    pub backend: &'a mut dyn SummaryBackend,
    pub options: SummaryOptions,
    pub pin_task_turn: bool,
    pub allowed_data_use: std::collections::BTreeSet<String>,
}
impl<'a> SummaryEngine<'a> {
    pub fn new(policy: CompactionPolicy, backend: &'a mut dyn SummaryBackend) -> Self {
        Self {
            policy,
            backend,
            options: SummaryOptions::default(),
            pin_task_turn: false,
            allowed_data_use: Default::default(),
        }
    }
}

impl EngineAdapter for SummaryEngine<'_> {
    fn count_tokens(&self, rows: &[Value]) -> usize {
        rough_tokens(rows, self.policy.image_cost)
    }
    fn compact(
        &mut self,
        rows: Vec<Value>,
        _tokens: usize,
        focus: Option<&str>,
        _force: bool,
        _bypass: bool,
    ) -> Result<EngineResult, String> {
        let cut = compress_window(&rows, self.policy, self.pin_task_turn);
        if cut.is_empty() {
            return Ok(EngineResult {
                messages: rows,
                ..Default::default()
            });
        }
        let middle = &rows[cut.middle_range()];
        let mut required = data_use_requirement(middle);
        if !required.is_subset(&self.allowed_data_use) {
            return Err("summary backend lacks required data-use permissions".into());
        }
        let mut state = SummaryState::default();
        self.options.focus_topic = focus.map(str::to_owned);
        self.options.max_tokens = self.policy.summary_budget(self.count_tokens(middle));
        self.options.bypass_cooldown = _bypass;
        let (text, fallback_used) =
            match generate_summary(middle, &self.options, &mut state, self.backend)? {
                Some(s) if !s.trim().is_empty() => (s, false),
                _ if !self.policy.abort_on_failure => (
                    build_static_fallback_summary(middle, &self.options, &state, self.backend),
                    true,
                ),
                _ => return Err("summary unavailable".into()),
            };
        let names = collect_ghosted_skill_names(middle);
        let text = reinject_pruned_skill_markers(&text, &names, |s| self.backend.redact(s));
        let summary=format!("{}\n\n{text}\n\n--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---",HANDOFF_PREFIXES[0]);
        let mut out = rows[..cut.head_end].to_vec();
        let mut tail = rows[cut.tail_start..].to_vec();
        let last = last_template_visible_role(&out);
        let first = tail.iter().position(|m| template_visible_role(m).is_some());
        let role = if last == Some("user") {
            "assistant"
        } else {
            "user"
        };
        let has_user = middle.iter().any(is_real_user_turn);
        if let Some(i) = first.filter(|i| template_visible_role(&tail[*i]) == Some(role)) {
            let target = &mut tail[i];
            required.extend(data_use_requirement([&*target]));
            let prefixed =
                append_text_to_content(&target["content"], &format!("{summary}\n\n"), true);
            target["content"] = prefixed;
            if let Some(map) = target.as_object_mut() {
                for key in [
                    "api_content",
                    "reasoning",
                    "reasoning_content",
                    "reasoning_details",
                    "codex_reasoning_items",
                    "_db_persisted",
                ] {
                    map.remove(key);
                }
            }
            target["_compressed_summary"] = json!(true);
            target["_compressed_summary_has_user_turn"] = json!(has_user);
            stamp_data_use(target, &required.into_iter().collect::<Vec<_>>());
        } else {
            let mut msg = json!({"role":role,"content":summary,"_compressed_summary":true,"_compressed_summary_has_user_turn":has_user});
            if let Some(ts) = middle
                .iter()
                .filter_map(|m| m["timestamp"].as_f64())
                .filter(|ts| *ts > 0.)
                .max_by(f64::total_cmp)
            {
                msg["timestamp"] = json!(ts);
            }
            stamp_data_use(&mut msg, &required.into_iter().collect::<Vec<_>>());
            out.push(msg);
        }
        out.extend(tail);
        ensure_compressed_has_user_turn(&rows, &mut out);
        Ok(EngineResult {
            messages: out,
            fallback_used,
            ..Default::default()
        })
    }
}
pub const ORDERED_PINNED_ROUTE_FIELDS: &[&str] = &[
    "provider", "model", "base_url", "api_key", "api_mode", "timeout",
];

crate::native::inputs::fields! {
    Kwargs {
        boundary_reason,
        old_session_id,
        persistence,
    }
    Msg {
        effect_disposition,
        tool_call_id => "",
        tool_calls => [],
    }
    Usage {
        completion_tokens => 0,
        prompt_tokens => 0,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Content {
        multimodal ["_multimodal"],
    }
    State {
        cooldown_until || 0.0,
        error,
        remaining_seconds || 0.0,
    }
}

pub const MIN_SUMMARY_TOKENS: usize = 2000;
pub const SUMMARY_RATIO: f64 = 0.20;
pub const SUMMARY_TOKENS_CEILING: usize = 10_000;
pub const SUMMARY_INPUT_MAX_CHARS: usize = 160_000;
pub const FALLBACK_SUMMARY_MAX_CHARS: usize = 8_000;
pub const FALLBACK_PREVIOUS_SUMMARY_MAX_CHARS: usize = 3_000;
pub const FALLBACK_TURN_MAX_CHARS: usize = 700;
pub const AUTO_FOCUS_MAX_TURNS: usize = 3;
pub const AUTO_FOCUS_TURN_MAX_CHARS: usize = 260;
pub const AUTO_FOCUS_MAX_CHARS: usize = 700;
pub const ACTIVE_TASK_MAX_CHARS: usize = 1400;
pub const MAX_TAIL_MESSAGE_FLOOR: usize = 8;
pub const SMALL_CTX_WINDOW_LIMIT: usize = 512_000;
pub const SMALL_CTX_THRESHOLD_PERCENT: f64 = 0.75;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        deterministic,
    }
}

crate::native::inputs::required! {
    Kwargs {
        session_db,
    }
    Msg {
        tool_calls,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Kwargs {
        session_db ["session_db"],
    }
}

crate::native::inputs::assign! {
    Msg {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Msg {
        role_is_not_tool ["role"] ne => "tool",
        role_is_system ["role"] eq => "system",
    }
    Route {
        deterministic_is_true ["deterministic"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Db {
        row: Option<Cooldown>,
        fail: bool,
    }
    impl CooldownStore for Db {
        type Error = ();
        fn read(&mut self, _: &str, _: f64) -> Result<Option<Cooldown>, ()> {
            if self.fail {
                Err(())
            } else {
                Ok(self.row.clone())
            }
        }
        fn record(&mut self, _: &str, row: Cooldown) -> Result<(), ()> {
            if self.fail {
                return Err(());
            }
            self.row = Some(row);
            Ok(())
        }
        fn clear(&mut self, _: &str) -> Result<(), ()> {
            self.row = None;
            Ok(())
        }
    }
    const NOW: Clock = Clock {
        wall: 100.,
        mono: 20.,
    };
    #[test]
    fn refresh_distinguishes_empty_from_unavailable() {
        let mut db = Db {
            fail: true,
            row: None,
        };
        let mut c = ContextCompressor::new("a");
        c.record_compression_failure_cooldown(NOW, 60., None, Some(&mut db));
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_some());
        assert_eq!(c.authoritative, Some(false));
        db.fail = false;
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_some());
        assert_eq!(c.authoritative, Some(true));
        c.record_compression_failure_cooldown(NOW, 15., Some("later".into()), Some(&mut db));
        assert_eq!(db.row.as_ref().unwrap().until, 160.);
        db.row = None;
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_none());
    }
    #[test]
    fn cancelled_cannot_clear_and_hygiene_is_separate() {
        let mut db = Db::default();
        let mut c = ContextCompressor::new("a");
        c.record_compression_failure_cooldown(NOW, 90., None, Some(&mut db));
        c.clear_compression_failure_cooldown(true, Some(&mut db));
        db.row.as_mut().unwrap().error = Some("Session hygiene compression timed out".into());
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_none());
        assert_eq!(c.deadline, 0.);
        c.clear_compression_failure_cooldown(false, Some(&mut db));
        assert!(db.row.is_none());
    }
}
