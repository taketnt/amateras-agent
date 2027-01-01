//! The session owner serializes restored replies with the same prompt ID.
use super::{
    session_contract::{
        AuthorityRefusal, Intent, SessionActor, SessionRef, SessionResult, Submission,
    },
    session_prompt_ledger as ledger,
};
use crate::persistence::{
    authority::admissions::{AdmissionRepository, AdmissionStatus},
    housekeeping::state_meta::StateMetaRepository,
};
use serde_json::{json, Value};
pub fn deadline(created: f64, timeout: Option<f64>) -> Option<f64> {
    timeout.filter(|v| *v > 0.0).map(|v| created + v)
}
pub struct PromptWindow<'a> {
    pub id: &'a str,
    pub generation: u64,
    pub epoch: u64,
    pub created_at: f64,
    pub deadline_at: Option<f64>,
}
impl PromptWindow<'_> {
    fn register(
        &self,
        store: &mut impl StateMetaRepository,
        session: &str,
        shown: &Value,
        kind: &str,
    ) -> SessionResult<bool> {
        let mut record = json!({"kind":kind,"prompt_id":self.id,"execution_generation":self.generation,"owner_epoch":self.epoch,"created_at":self.created_at,"deadline_at":self.deadline_at,"choices":shown["choices"]});
        if kind == "clarify" {
            record["question"] = json!(shown["question"].as_str().unwrap_or_default());
            record["multi_select"] = json!(shown["multi_select"] == true);
        }
        ledger::record_open(store, session, &record)
    }
    pub fn open_approval(
        &self,
        store: &mut impl StateMetaRepository,
        session: &str,
        shown: &Value,
    ) -> SessionResult<bool> {
        self.register(store, session, shown, "approval")
    }
    pub fn open_clarify(
        &self,
        store: &mut impl StateMetaRepository,
        session: &str,
        shown: &Value,
    ) -> SessionResult<bool> {
        if shown.as_object().is_none_or(|obj| obj.is_empty()) {
            return Ok(false);
        }
        self.register(store, session, shown, "clarify")
    }
}
pub fn restored_prompts(
    store: &impl StateMetaRepository,
    session: &str,
    epoch: u64,
    now: f64,
    lost: &[u64],
) -> Vec<Value> {
    ledger::restorable(store, session, epoch, now, lost).unwrap_or_default()
}
pub fn answer_value<'a>(kind: &str, response: &'a Value) -> Option<&'a str> {
    let obj = response.as_object()?;
    let key = match kind {
        "clarify" => "answer",
        "approval" => "choice",
        _ => return None,
    };
    let include = kind == "approval" && response["include"].is_array();
    if obj.len() != 1 + usize::from(include) {
        return None;
    }
    response[key].as_str()
}
pub struct Reply<'a> {
    pub actor: &'a SessionActor,
    pub target: &'a SessionRef,
    pub prompt: &'a str,
    pub generation: u64,
    pub epoch: u64,
    pub now: f64,
    pub kind: &'a str,
    pub pending: bool,
}
fn unavailable<E>(_: E) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
impl Reply<'_> {
    pub fn gate_answer(
        &self,
        store: &mut impl StateMetaRepository,
        admissions: &impl AdmissionRepository,
        response: &Value,
        live: impl FnOnce() -> SessionResult<Value>,
        submit: impl FnOnce(Submission) -> SessionResult<()>,
        settle_shown: impl FnOnce(),
    ) -> SessionResult<Value> {
        let Some(value) = answer_value(self.kind, response).filter(|_| !self.prompt.is_empty())
        else {
            return live();
        };
        let session = &self.target.session_id;
        let principal = self.actor.subject.as_str();
        let mut answer = ledger::Answer {
            kind: self.kind,
            generation: self.generation,
            epoch: self.epoch,
            now: self.now,
            principal,
            lost: &[],
            skipped: value.trim().is_empty(),
        };
        if self.pending {
            if let Err(e) = ledger::check_live_answer(store, session, self.prompt, &answer) {
                if e.reason != "storage_unavailable" {
                    return Err(e);
                }
            }
            let receipt = live()?;
            if receipt["status"] == "resolved" {
                let _ = ledger::record_live_answer(store, session, self.prompt, self.now);
            }
            return Ok(receipt);
        }
        let lost: Vec<_> = admissions
            .list(session, false)
            .map_err(unavailable)?
            .into_iter()
            .filter(|r| r.status == AdmissionStatus::Unknown)
            .filter_map(|r| u64::try_from(r.generation?).ok())
            .collect();
        answer.lost = &lost;
        if self.kind == "clarify" {
            self.actor.require(self.target, "session:submit")?
        }
        let (verdict, row) = match ledger::answer(store, session, self.prompt, &answer) {
            Err(e) if e.reason == "storage_unavailable" => return live(),
            r => r?,
        };
        if verdict == "untracked" {
            return live();
        }
        let Some(record) = row else { return live() };
        let request = format!("clarify-restored:{}", self.prompt);
        let admitted = || {
            admissions
                .find(principal, session, &request)
                .map(|r| r.is_some())
                .map_err(unavailable)
        };
        let retry = verdict == "already_resolved"
            && lost.contains(&self.generation)
            && !answer.skipped
            && record["skipped"] != true
            && record["delivery"] == "restored"
            && record["principal_id"] == principal
            && !admitted()?;
        if verdict != "accepted" && !retry {
            return Ok(json!({"status":"already_resolved","prompt_id":self.prompt}));
        }
        if !answer.skipped {
            let question = record["question"].as_str().unwrap_or_default().trim();
            let text = if question.is_empty() {
                value.to_owned()
            } else {
                format!("(Reply to your question: {question})\n{value}")
            };
            let submission = Submission {
                request_id: request.clone(),
                session_ref: self.target.clone(),
                payload: [("text".into(), Value::String(text))].into_iter().collect(),
                intent: Intent::Queue,
                interrupt_admission_id: None,
            };
            if let Err(e) = submit(submission) {
                if e.reason != "admission_conflict" || e.field.as_deref() != Some("request_id") {
                    if admitted()? {
                        settle_shown()
                    } else {
                        ledger::release(store, session, self.prompt, principal)?
                    }
                    return Err(e);
                }
            }
        }
        settle_shown();
        Ok(json!({"status":"resolved","prompt_id":self.prompt}))
    }
}

crate::native::inputs::fields! {
    Response {
        include,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        timeout_s,
    }
    Record {
        delivery,
        principal_id,
        question || "",
        skipped,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        status,
    }
}

crate::native::inputs::required! {
    Data {
        request_id,
    }
    Record {
        prompt_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Shown {
        choices,
        multi_select,
        optional,
        question => "",
    }
}

crate::native::inputs::checks! {
    Receipt {
        status_is_resolved ["status"] eq => "resolved",
    }
    Shown {
        has_multi_select ["multi_select"] truthy,
        has_optional ["optional"] truthy,
    }
}

crate::native::inputs::normalized! {
    Record {
        question_strip ["question"] trim true true => "",
    }
}
