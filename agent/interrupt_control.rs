//! Turn-local interruption and steering. Native clients and tool workers
//! receive signals outside the state mutex, never through a global flag.
use super::interrupt_compat::InterruptTarget;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};
pub const HARD_STOP: &str = "explicit stop requested";
pub const NEW_MESSAGE: &str = "user sent a new message";
pub const USER_INTERRUPT: &str = "user interrupt";
pub const USER_INTERRUPT_REASONS: [&str; 3] = [HARD_STOP, NEW_MESSAGE, USER_INTERRUPT];
const STAGE: &str = "_amateras_steer_stage_id";

#[derive(Clone, Debug, Default)]
pub struct SteerPart {
    pub text: String,
    pub ticket: Option<String>,
    pub voice: Option<String>,
    pub submission: Option<String>,
}
impl SteerPart {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct TurnEndSettlement {
    pub leftover: Option<String>,
    pub user_stop: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fate {
    Pending,
    Sent,
    Unconfirmed,
    Answered,
}
impl Fate {
    fn evidence(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sent | Self::Unconfirmed => "needs_confirmation",
            Self::Answered => "consumed",
        }
    }
}
pub enum Signal {
    CancelBeforeCommit(bool),
    Abort(&'static str),
    Tools(Option<String>),
    YieldTools,
}
pub enum NativeOutcome {
    Accepted,
    Ambiguous,
    Rejected,
}
#[derive(Default)]
struct State {
    requested: bool,
    hard: bool,
    reason: Option<String>,
    message: Option<String>,
    pub intervened: bool,
    pub steered: bool,
    generation: u64,
    model: bool,
    tools: bool,
    pending: Vec<SteerPart>,
    redirects: Vec<SteerPart>,
    fates: BTreeMap<String, Fate>,
    last: [Vec<SteerPart>; 2],
    leftover: Vec<SteerPart>,
    seq: u64,
    staged: BTreeMap<u64, Vec<SteerPart>>,
}
impl State {
    fn reset(&mut self, preserve: bool, cancel: bool) {
        self.requested = false;
        self.hard = false;
        self.reason = None;
        self.message = None;
        if !preserve {
            self.redirects.clear();
        }
        if cancel {
            for part in self.pending.drain(..) {
                if let Some(t) = part.ticket {
                    self.fates.insert(t, Fate::Pending);
                }
            }
        }
    }
    fn user_stop(&self) -> bool {
        self.hard && self.reason.as_deref() == Some(HARD_STOP)
    }
}
fn joined(parts: &[SteerPart], redirect: bool) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    Some(
        parts
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join(if redirect {
                "\n\n[Additional user correction]\n"
            } else {
                "\n"
            }),
    )
}
fn name_row(row: &mut Value, parts: &[SteerPart]) {
    let ids = parts
        .iter()
        .filter_map(|p| p.submission.as_deref())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if ids.is_empty() || !row.is_object() {
        return;
    }
    if !row["display_metadata"].is_object() {
        row["display_metadata"] = json!({});
    }
    row["display_metadata"]["submission_id"] = ids[0].into();
    if ids.len() > 1 {
        row["display_metadata"]["submission_ids"] = json!(ids);
    }
}
type Hook = Arc<dyn Fn(Signal) + Send + Sync>;
#[derive(Default)]
pub struct InterruptControl {
    state: Mutex<State>,
    pub children: Mutex<Vec<Arc<dyn InterruptTarget>>>,
    pub signal: Option<Hook>,
}
impl InterruptTarget for InterruptControl {
    fn active_children(&self) -> Vec<Arc<dyn InterruptTarget>> {
        self.children
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn interrupt(&self, message: Option<&str>, reason: Option<&str>) -> bool {
        self.request(message, false, reason, None)
    }
    fn hard_interrupt(&self, message: Option<&str>, reason: Option<&str>) -> bool {
        self.request(message, true, reason, None)
    }
}
impl InterruptControl {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn emit(&self, signal: Signal) {
        if let Some(callback) = &self.signal {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(signal)));
        }
    }
    pub fn begin_turn_steering(&self) {
        let mut s = self.lock();
        s.intervened = false;
        s.steered = !s.pending.is_empty();
    }
    pub fn intervention(&self) -> (bool, bool) {
        let s = self.lock();
        (s.intervened, s.steered)
    }
    pub fn set_active(&self, model: bool, tools: bool) {
        let mut s = self.lock();
        s.model = model;
        s.tools = tools;
    }
    pub fn set_generation(&self, generation: u64) {
        self.lock().generation = generation;
    }
    pub fn is_interrupt_requested(&self) -> bool {
        self.lock().requested
    }
    pub fn is_user_stop(&self) -> bool {
        self.lock().user_stop()
    }
    pub fn reason(&self) -> Option<String> {
        self.lock().reason.clone()
    }
    pub fn message(&self) -> Option<String> {
        self.lock().message.clone()
    }
    pub fn request(
        &self,
        message: Option<&str>,
        hard: bool,
        reason: Option<&str>,
        generation: Option<u64>,
    ) -> bool {
        let reason = reason.filter(|s| !s.is_empty()).unwrap_or(if hard {
            HARD_STOP
        } else if message.is_some_and(|s| !s.is_empty()) {
            NEW_MESSAGE
        } else {
            USER_INTERRUPT
        });
        if generation.is_some_and(|g| g != self.lock().generation) {
            return false;
        }
        if hard {
            self.emit(Signal::CancelBeforeCommit(true));
        }
        {
            let mut s = self.lock();
            if generation.is_some_and(|g| g != s.generation) {
                return false;
            }
            if !(reason == "gateway shutdown"
                && s.requested
                && s.reason
                    .as_deref()
                    .is_some_and(|v| USER_INTERRUPT_REASONS.contains(&v)))
            {
                s.message = message.map(str::to_owned);
                s.reason = Some(reason.to_owned());
            }
            s.requested = true;
            s.intervened = true;
            s.hard |= hard;
            s.redirects.clear();
        }
        if hard {
            self.emit(Signal::CancelBeforeCommit(false));
        }
        self.emit(Signal::Abort("interrupt_abort"));
        self.emit(Signal::Tools(Some(reason.into())));
        for child in self.active_children() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if hard {
                    child.hard_interrupt(message, Some(reason))
                } else {
                    child.interrupt(message, None)
                }
            }));
        }
        true
    }
    pub fn clear_interrupt(&self, preserve_redirect: bool, hard_cancel: bool) -> bool {
        let mut s = self.lock();
        if preserve_redirect && s.redirects.is_empty() {
            return false;
        }
        s.reset(preserve_redirect, hard_cancel);
        drop(s);
        self.emit(Signal::Tools(None));
        true
    }
    pub fn settle_turn_end_steer(&self) -> TurnEndSettlement {
        let mut s = self.lock();
        let user_stop = s.user_stop();
        let mut leftover = None;
        if !user_stop {
            let (kept, other): (Vec<_>, Vec<_>) =
                s.pending.drain(..).partition(|p| p.ticket.is_some());
            s.pending = kept;
            leftover = joined(&other, false);
            if leftover.is_some() {
                s.leftover = other;
            }
        }
        s.reset(false, user_stop);
        s.staged.clear();
        drop(s);
        self.emit(Signal::Tools(None));
        TurnEndSettlement {
            leftover,
            user_stop,
        }
    }
    pub fn name_leftover_row(&self, text: &str, row: &mut Value) {
        let parts = std::mem::take(&mut self.lock().leftover);
        if joined(&parts, false).as_deref() == Some(text.trim())
            && row["display_metadata"].get("submission_id").is_none()
        {
            name_row(row, &parts);
        }
    }
    pub fn steer(&self, mut part: SteerPart) -> bool {
        part.text = part.text.trim().to_owned();
        if part.text.is_empty() {
            return false;
        }
        let mut s = self.lock();
        s.pending.push(part);
        s.steered = true;
        s.intervened = true;
        true
    }
    pub fn native_redirect(
        &self,
        part: SteerPart,
        send: impl FnOnce(&str) -> NativeOutcome,
    ) -> bool {
        let text = part.text.trim();
        if text.is_empty() {
            return false;
        }
        {
            let mut s = self.lock();
            if s.requested {
                return false;
            }
            if let Some(t) = &part.ticket {
                s.fates.insert(t.clone(), Fate::Unconfirmed);
            }
        }
        let result = send(text);
        let mut s = self.lock();
        if matches!(result, NativeOutcome::Rejected) {
            if let Some(t) = part.ticket {
                s.fates.remove(&t);
            }
            return false;
        }
        s.intervened = true;
        s.steered = true;
        true
    }
    pub fn redirect(&self, mut part: SteerPart) -> bool {
        part.text = part.text.trim().into();
        if part.text.is_empty() {
            return false;
        }
        let mut s = self.lock();
        if s.tools {
            s.pending.push(part);
            s.intervened = true;
            s.steered = true;
            drop(s);
            self.emit(Signal::YieldTools);
            return true;
        }
        if !s.model || (s.requested && s.redirects.is_empty()) {
            return false;
        }
        if let Some(t) = &part.ticket {
            s.fates.insert(t.clone(), Fate::Pending);
        }
        s.redirects.push(part);
        s.requested = true;
        s.message = None;
        s.intervened = true;
        s.steered = true;
        drop(s);
        self.emit(Signal::Abort("redirect_abort"));
        true
    }
    pub fn has_pending_redirect(&self) -> bool {
        !self.lock().redirects.is_empty()
    }
    pub fn hand_back_unapplied_redirect(&self) {
        let mut s = self.lock();
        let parts = std::mem::take(&mut s.redirects);
        s.pending
            .extend(parts.into_iter().filter(|p| p.ticket.is_none()));
    }
    /// Commit the pending parts and their identities together at the transport boundary.
    pub(crate) fn take_steer_for_dispatch(&self) -> Option<Value> {
        let mut s = self.lock();
        if s.requested {
            return None;
        }
        let text = joined(&s.pending, false)?;
        let parts = std::mem::take(&mut s.pending);
        let mut row = super::prompt_builder::steer_user_row(&text);
        name_row(&mut row, &parts);
        for ticket in parts.iter().filter_map(|p| p.ticket.as_ref()) {
            s.fates.insert(ticket.clone(), Fate::Sent);
        }
        s.last[0] = parts;
        Some(row)
    }
    pub fn drain_pending(&self, redirect: bool) -> Option<String> {
        let mut s = self.lock();
        let parts = if redirect {
            std::mem::take(&mut s.redirects)
        } else {
            std::mem::take(&mut s.pending)
        };
        for p in &parts {
            if let Some(t) = &p.ticket {
                s.fates.insert(t.clone(), Fate::Sent);
            }
        }
        let text = joined(&parts, redirect);
        s.last[usize::from(redirect)] = parts;
        text
    }
    pub fn last_drained_parts(&self, redirect: bool) -> Vec<SteerPart> {
        self.lock().last[usize::from(redirect)].clone()
    }
    pub fn stage_row(&self, redirect: bool, text: &str, row: &mut Value) {
        let mut s = self.lock();
        let parts = s.last[usize::from(redirect)].clone();
        if joined(&parts, redirect).as_deref() != Some(text) || !row.is_object() {
            return;
        }
        name_row(row, &parts);
        if parts.iter().any(|p| p.ticket.is_some()) {
            s.seq += 1;
            let seq = s.seq;
            row[STAGE] = seq.into();
            s.staged.insert(seq, parts);
        }
    }
    pub fn requeue_drained_steer(&self, text: &str) {
        let mut s = self.lock();
        let mut parts = std::mem::take(&mut s.last[0]);
        if joined(&parts, false).as_deref() != Some(text) {
            parts = vec![SteerPart::new(text)];
        }
        for p in &parts {
            if let Some(t) = &p.ticket {
                s.fates.remove(t);
            }
        }
        s.pending.extend(parts);
    }
    pub fn detach_undispatched_steer_rows(&self, rows: &mut Vec<Value>) -> Vec<Value> {
        let s = self.lock();
        let i = rows.iter().position(|r| {
            r["_db_persisted"] != true
                && r[STAGE].as_u64().is_some_and(|n| s.staged.contains_key(&n))
        });
        i.map(|n| rows.split_off(n)).unwrap_or_default()
    }
    pub fn note_model_dispatch(&self, rows: &mut [Value]) {
        let mut s = self.lock();
        for row in rows {
            if row[STAGE]
                .as_u64()
                .and_then(|id| s.staged.remove(&id))
                .is_some()
            {
                row.as_object_mut().unwrap().remove(STAGE);
            }
        }
    }
    pub fn take_back_undispatched_steers(&self, rows: &mut Vec<Value>) -> usize {
        let mut s = self.lock();
        let mut restored = Vec::new();
        let mut count = 0;
        for (stage, parts) in std::mem::take(&mut s.staged) {
            if let Some(i) = rows.iter().position(|r| r[STAGE].as_u64() == Some(stage)) {
                rows[i].as_object_mut().unwrap().remove(STAGE);
                if rows[i]["_db_persisted"] == true {
                    continue;
                }
                rows.remove(i);
                for p in &parts {
                    if let Some(t) = &p.ticket {
                        s.fates.remove(t);
                    }
                }
                restored.extend(parts);
                count += 1;
            } else {
                s.staged.insert(stage, parts);
            }
        }
        restored.append(&mut s.pending);
        s.pending = restored;
        count
    }
    pub fn note_model_response(&self) {
        let mut s = self.lock();
        let State { fates, staged, .. } = &mut *s;
        for (ticket, state) in fates {
            if *state == Fate::Sent
                && !staged
                    .values()
                    .flatten()
                    .any(|p| p.ticket.as_ref() == Some(ticket))
            {
                *state = Fate::Answered;
            }
        }
    }
    pub fn steer_evidence(&self, ticket: &str) -> Option<&'static str> {
        self.lock()
            .fates
            .get(ticket)
            .filter(|&&f| f != Fate::Pending)
            .map(|f| f.evidence())
    }
    pub fn reconcile_steer_tickets(&self) -> BTreeMap<String, &'static str> {
        let s = self.lock();
        let mut result = s
            .fates
            .iter()
            .map(|(k, f)| (k.clone(), f.evidence()))
            .collect::<BTreeMap<_, _>>();
        for part in s
            .pending
            .iter()
            .chain(&s.redirects)
            .chain(s.staged.values().flatten())
        {
            if let Some(ticket) = &part.ticket {
                result.insert(ticket.clone(), "pending");
            }
        }
        result
    }
    pub fn withdraw_steer(&self, ticket: &str) -> bool {
        let mut s = self.lock();
        let had = s.redirects.len();
        s.redirects.retain(|p| p.ticket.as_deref() != Some(ticket));
        let clear = had > 0 && s.redirects.is_empty() && s.requested;
        if clear {
            s.reset(false, false);
        }
        let before = s.pending.len();
        s.pending.retain(|p| p.ticket.as_deref() != Some(ticket));
        let withdrawn = s.fates.remove(ticket) == Some(Fate::Pending) || s.pending.len() != before;
        drop(s);
        if clear {
            self.emit(Signal::Tools(None));
        }
        withdrawn
    }
}
pub fn interrupt_issuer(reason: Option<&str>) -> Option<String> {
    reason
        .filter(|s| !s.is_empty() && !USER_INTERRUPT_REASONS.contains(s))
        .map(|s| s.trim().replace(' ', "_"))
}
pub fn interrupted_during_api_call_reason(reason: Option<&str>) -> String {
    interrupt_issuer(reason)
        .map(|s| format!("interrupted_during_api_call({s})"))
        .unwrap_or_else(|| "interrupted_during_api_call".into())
}
pub fn cancellation_metadata(reason: Option<&str>, started: bool) -> Value {
    let issuer = interrupt_issuer(reason);
    let error = if issuer.is_some() {
        "tool_interrupted"
    } else if reason == Some(USER_INTERRUPT) {
        "keyboard_interrupt"
    } else {
        "user_interrupt"
    };
    let why = match reason {
        None | Some("") => "Turn interrupted".into(),
        Some(r) if USER_INTERRUPT_REASONS.contains(&r) => r[..1].to_uppercase() + &r[1..],
        Some(r) => format!("Turn aborted — {}", r.replace('_', " ")),
    };
    let what = if started {
        "interrupted while running; its effects are unknown"
    } else {
        "cancelled"
    };
    json!({"error_type":error,"error_message":format!("Tool execution {what}. {why}"),
        "cancellation":{"issuer":issuer.as_deref().unwrap_or("user"),"phase":if started{"in_flight"}else{"not_started"}}})
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        display_metadata || {},
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Own {
        submission_id ["submission_id"],
    }
}

crate::native::inputs::assign! {
    Row {
        set_display_metadata ["display_metadata"],
    }
}
