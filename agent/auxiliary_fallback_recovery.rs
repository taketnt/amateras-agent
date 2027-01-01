//! Pure fallback decisions over classified errors and opaque pool slot numbers.
//! No provider calls, credential refresh, pool mutation or environment reads.
use super::auxiliary_error_policy::{auth_refresh, fallback_label, resend_cannot_help, Failure};
use super::auxiliary_profile_gates::PROFILE_REASONING_KEYS;
use super::auxiliary_reasoning_floor::{with_reasoning_floor, ReasoningApproval};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repair {
    Temperature,
    StructuredOutput,
    ReasoningFloor,
    OmitReasoning,
    MaxTokens,
}

impl Repair {
    fn apply(self, request: &mut Value, approval: ReasoningApproval) {
        if self == Self::ReasoningFloor {
            if let Some(next) = with_reasoning_floor(request, approval) {
                *request = next;
            }
            return;
        }
        let Some(fields) = request.as_object_mut() else {
            return;
        };
        match self {
            Self::Temperature => {
                fields.remove("temperature");
            }
            Self::StructuredOutput => {
                fields.remove("response_format");
                if let Some(text) = fields.get_mut("text").and_then(Value::as_object_mut) {
                    text.remove("format");
                }
            }
            Self::MaxTokens => {
                fields.remove("max_tokens");
                fields.remove("max_completion_tokens");
            }
            Self::OmitReasoning if approval == ReasoningApproval::Approved => {
                fields.remove("_reasoning_config");
                for k in PROFILE_REASONING_KEYS {
                    fields.remove(*k);
                }
                if let Some(body) = fields.get_mut("extra_body").and_then(Value::as_object_mut) {
                    for k in PROFILE_REASONING_KEYS {
                        body.remove(*k);
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn reapply_repairs(
    mut request: Value,
    repairs: &[Repair],
    approval: ReasoningApproval,
) -> Value {
    for repair in repairs {
        repair.apply(&mut request, approval);
    }
    request
}

pub fn entry_pins(entry: &Value) -> (&str, bool) {
    let pinned = ["api_key", "key_env", "api_key_env"]
        .iter()
        .any(|k| entry[*k].as_str().is_some_and(|s| !s.trim().is_empty()));
    (
        entry["base_url"].as_str().unwrap_or_default().trim(),
        pinned,
    )
}

pub struct PoolRoute<'a> {
    pub fallback_label: &'a str,
    pub key_pinned: bool,
    pub current_slot: usize,
    pub live_slots: &'a [usize],
}

pub fn pooled_fallback_in_use(route: &PoolRoute<'_>, failure: &Failure<'_>) -> bool {
    !route.fallback_label.is_empty()
        && !route.key_pinned
        && failure.verdict.should_rotate_credential
        && route.live_slots.contains(&route.current_slot)
        && route.live_slots.iter().any(|s| *s != route.current_slot)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recovery {
    ReviewRepair(Repair),
    ReviewRefresh,
    ReviewSlot(usize),
    Quarantine(String),
    Propagate,
}

#[derive(Default)]
pub struct CandidateLadder {
    repairs: Vec<Repair>,
    refused: HashSet<usize>,
    refresh_offered: HashSet<usize>,
}

impl CandidateLadder {
    pub fn repairs(&self) -> &[Repair] {
        &self.repairs
    }

    /// The host supplies confirmed rejection categories. No inference is attempted here.
    pub fn parameter_rung(
        &self,
        failure: &Failure<'_>,
        request: &Value,
        rejected: &[Repair],
    ) -> Option<Recovery> {
        if resend_cannot_help(failure.verdict) {
            return None;
        }
        for repair in [
            Repair::Temperature,
            Repair::StructuredOutput,
            Repair::ReasoningFloor,
            Repair::OmitReasoning,
            Repair::MaxTokens,
        ] {
            if !rejected.contains(&repair) || self.repairs.contains(&repair) {
                continue;
            }
            let mut proposal = request.clone();
            repair.apply(&mut proposal, ReasoningApproval::Approved);
            if &proposal != request {
                return Some(Recovery::ReviewRepair(repair));
            }
        }
        None
    }

    /// Record only repairs the caller has explicitly applied to this candidate.
    pub fn record_repair(&mut self, repair: Repair) {
        if !self.repairs.contains(&repair) {
            self.repairs.push(repair);
        }
    }

    pub fn candidate_ladder(&mut self, route: &PoolRoute<'_>, failure: &Failure<'_>) -> Recovery {
        if resend_cannot_help(failure.verdict)
            || failure.verdict.error_context["hook_declines_fallback"] == true
        {
            return Recovery::Propagate;
        }
        let stale = auth_refresh(failure.verdict);
        if stale
            && !route.fallback_label.is_empty()
            && self.refresh_offered.insert(route.current_slot)
        {
            return Recovery::ReviewRefresh;
        }
        if pooled_fallback_in_use(route, failure) {
            self.refused.insert(route.current_slot);
            if let Some(slot) = route
                .live_slots
                .iter()
                .copied()
                .find(|slot| !self.refused.contains(slot))
            {
                return Recovery::ReviewSlot(slot);
            }
        }
        if stale {
            return Recovery::Quarantine("auth error".into());
        }
        fallback_label(failure, !self.repairs.is_empty())
            .map_or(Recovery::Propagate, Recovery::Quarantine)
    }
}

crate::native::inputs::fields! {
    Kwargs {
        max_completion_tokens,
        max_tokens,
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Kwargs {
        max_tokens_or_max_completion_tokens ["max_tokens", "max_completion_tokens"],
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim true true => "",
    }
}
