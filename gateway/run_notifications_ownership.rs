//! Prove the completion owner before admitting a notification to a chat.
use super::session_lifecycle::{chat_owned, is_delegate_child_row};
use crate::{
    agent::completion_notices::rendering as render,
    persistence::{
        conversation::{
            lineage::LineageRepository,
            sessions::{SessionRecord, SessionRepository},
        },
        core::identity::SessionId,
    },
};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const MAX_DELEGATE_PROVENANCE_HOPS: usize = 16;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Deliver(String),
    Retry,
    Terminal,
}
pub fn local_completion_card(e: &Value) -> Value {
    let (kind, text) = match e["type"].as_str() {
        Some("completion") => (
            render::PROCESS_COMPLETE_DISPLAY_KIND,
            render::process_completion_display_text(std::slice::from_ref(e)),
        ),
        Some("async_delegation") => (
            "async_delegation_complete",
            render::async_delegation_display_text(e),
        ),
        Some("heartbeat") => (
            render::HEARTBEAT_DISPLAY_KIND,
            render::heartbeat_display_text(e),
        ),
        Some("hook_wake") => ("hook_wake", render::hook_wake_display_text(e)),
        _ => return json!({}),
    };
    json!({"display_kind":kind,"display_text":text})
}
fn boundary(row: &SessionRecord) -> bool {
    row.ended_at.is_some()
        && matches!(
            row.end_reason.as_deref(),
            Some("session_reset" | "user_exit" | "session_switch" | "new_session")
        )
}
fn parent(row: &SessionRecord) -> Option<String> {
    json!(row.model_config)["_delegate_from"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

pub struct Ownership<'a, S, L> {
    pub sessions: &'a S,
    pub lineage: &'a L,
}
impl<S: SessionRepository, L: LineageRepository> Ownership<'_, S, L> {
    fn row(&self, id: &str) -> Result<SessionRecord, Verdict> {
        self.sessions
            .get(SessionId(id.into()))
            .map_err(|_| Verdict::Retry)?
            .ok_or(Verdict::Terminal)
    }
    fn tip(&self, id: &str) -> Result<String, Verdict> {
        self.lineage
            .tip(SessionId(id.into()))
            .map(|s| s.0)
            .map_err(|_| Verdict::Retry)
    }
    pub fn compression_target(&self, pinned: &str, current: &str) -> Verdict {
        let Ok(tip) = self.tip(pinned) else {
            return Verdict::Retry;
        };
        if tip.is_empty() || tip == pinned || !self.row(&tip).is_ok_and(|r| r.ended_at.is_none()) {
            return Verdict::Retry;
        }
        if current.is_empty() || current == pinned || current == tip {
            return Verdict::Deliver(tip);
        }
        let Ok(row) = self.row(current) else {
            return Verdict::Retry;
        };
        if row.ended_at.is_some() && row.end_reason.as_deref() == Some("compression") {
            let Ok(route_tip) = self.tip(current) else {
                return Verdict::Retry;
            };
            if route_tip.is_empty() || route_tip == current {
                return Verdict::Retry;
            }
            if route_tip == tip {
                return Verdict::Deliver(tip);
            }
        }
        Verdict::Terminal
    }
    pub fn closed_local_target(&self, pinned: &str, current: &str, local: bool) -> Option<String> {
        if !local {
            return None;
        }
        let row = self.row(pinned).ok()?;
        let row = if row.end_reason.as_deref() == Some("compression") {
            self.row(&self.tip(pinned).ok()?).ok()?
        } else {
            row
        };
        (row.session_id.0 == current
            && row.ended_at.is_some()
            && row.end_reason.as_deref() != Some("compression"))
        .then_some(row.session_id.0)
    }
    /// The proof callback must check the session key and refuse a reset route.
    pub fn lookup_owner(
        &self,
        pinned: &str,
        current: &str,
        proof: &dyn Fn(&str, &str) -> Option<bool>,
    ) -> Verdict {
        let mut id = pinned.to_owned();
        let mut saved: Option<String> = None;
        let mut proof_route = String::new();
        let mut seen = HashSet::new();
        for hops in 0..=MAX_DELEGATE_PROVENANCE_HOPS {
            if id.is_empty() || !seen.insert(id.clone()) {
                return Verdict::Terminal;
            }
            let row = match self.row(&id) {
                Ok(row) => row,
                Err(v) => return v,
            };
            let cfg = json!(row.model_config);
            let deliver = || Verdict::Deliver(saved.clone().unwrap_or_else(|| id.clone()));
            if boundary(&row)
                || (!proof_route.is_empty() && chat_owned(&cfg) && parent(&row).is_some())
            {
                if proof_route.is_empty()
                    || (boundary(&row) && row.end_reason.as_deref() != Some("session_switch"))
                {
                    return Verdict::Terminal;
                }
                return match proof(&proof_route, &id) {
                    None => Verdict::Retry,
                    Some(true) => deliver(),
                    Some(false) => Verdict::Terminal,
                };
            }
            if saved.is_none() && id == current {
                if !is_delegate_child_row(&row) {
                    return deliver();
                }
                saved = Some(id.clone());
                proof_route = id.clone();
            } else if saved.is_none()
                && !current.is_empty()
                && row.end_reason.as_deref() == Some("compression")
            {
                let Ok(tip) = self.tip(&id) else {
                    return Verdict::Retry;
                };
                if tip == current {
                    let Ok(t) = self.row(current) else {
                        return Verdict::Retry;
                    };
                    if !is_delegate_child_row(&t) {
                        return deliver();
                    }
                    if parent(&t).is_some() || parent(&row).is_none() {
                        id = tip;
                        continue;
                    }
                    saved = Some(id.clone());
                }
            }
            if !row.model_config.contains_key("_delegate_from") {
                if row.source == "subagent"
                    || (row.created_source.as_deref() == Some("subagent") && !chat_owned(&cfg))
                {
                    return Verdict::Terminal;
                }
                return Verdict::Deliver(saved.unwrap_or(id));
            }
            if hops == MAX_DELEGATE_PROVENANCE_HOPS {
                return Verdict::Terminal;
            }
            let Some(p) = parent(&row) else {
                return Verdict::Terminal;
            };
            id = p;
        }
        Verdict::Terminal
    }

    pub fn resolve(
        &self,
        pinned: &str,
        current: &str,
        proof: &dyn Fn(&str, &str) -> Option<bool>,
    ) -> Verdict {
        let id = match self.lookup_owner(pinned, current, proof) {
            Verdict::Deliver(id) => id,
            other => return other,
        };
        let Ok(row) = self.row(&id) else {
            return Verdict::Retry;
        };
        if boundary(&row) {
            return Verdict::Terminal;
        }
        if row.ended_at.is_none() {
            return Verdict::Deliver(id);
        }
        if row.end_reason.as_deref() == Some("compression") {
            return self.compression_target(&id, current);
        }
        if current.is_empty() {
            Verdict::Retry
        } else {
            Verdict::Deliver(current.into())
        }
    }
}
/// The host must compare-and-swap both the route and the observed generation.
pub fn bind(
    verdict: Verdict,
    current: &str,
    generation: u64,
    cas: impl FnOnce(&str, &str, u64) -> bool,
) -> Verdict {
    if let Verdict::Deliver(target) = &verdict {
        if !cas(current, target, generation) {
            return Verdict::Terminal;
        }
    }
    verdict
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Evt {
        display_text ["_display_text"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Config {
        delegate_from ["_delegate_from"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        delegate_from ["_delegate_from"],
    }
    Evt {
        parent_session_id || "",
        session_id,
        session_key || "",
    }
}

crate::native::inputs::normalized! {
    Evt {
        parent_session_id_strip ["parent_session_id"] trim true true => "",
    }
}
