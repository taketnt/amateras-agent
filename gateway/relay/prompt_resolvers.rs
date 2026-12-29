//! Resolve only a host-issued, unexpired prompt for an authenticated chat actor.
use crate::{
    approval::gate::Choice,
    gateway::{
        approval_actor::{Actor, Authority},
        platforms::base_exec_approval::{CardProof, ExecApprovalPrompt},
    },
};
use std::collections::{HashMap, VecDeque};
pub enum Kind {
    Exec(ExecApprovalPrompt),
    Slash,
    Clarify(Vec<String>),
}
pub enum Answer {
    Exec(Choice),
    Slash(Choice),
    Clarify(String),
    AwaitText { literal: bool },
}
pub struct Prompt {
    pub authority: Authority,
    pub session: String,
    pub request: String,
    pub kind: Kind,
    pub expires_at: f64,
}
#[derive(Default)]
pub struct PromptResolvers {
    pending: HashMap<String, Prompt>,
    resolved: VecDeque<String>,
}
impl PromptResolvers {
    pub fn register(&mut self, id: &str, p: Prompt) -> Result<(), &'static str> {
        if id.is_empty()
            || self.pending.contains_key(id)
            || self.resolved.iter().any(|s| s == id)
            || !p.expires_at.is_finite()
            || p.session.is_empty()
            || p.request.is_empty()
        {
            return Err("invalid prompt");
        }
        self.pending.insert(id.to_owned(), p);
        Ok(())
    }
    pub fn resolve(
        &mut self,
        PromptReply {
            id,
            session,
            request,
            actor,
            admitted,
            option,
            now,
            proof,
        }: PromptReply<'_>,
        settle: impl FnOnce(Answer) -> bool,
    ) -> Result<bool, &'static str> {
        let p = self.pending.get(id).ok_or("expired prompt")?;
        if !now.is_finite() || now >= p.expires_at || session != p.session || request != p.request {
            return Err("expired prompt");
        }
        let choice = match (&p.kind, option) {
            (Kind::Clarify(_), _) => Choice::Once,
            (_, "once") => Choice::Once,
            (Kind::Exec(_), "session") => Choice::Session,
            (_, "always") => Choice::Always,
            _ => Choice::Deny,
        };
        if !admitted || !p.authority.may_answer(actor, choice, admitted) {
            return Err("permission denied");
        }
        let answer = match &p.kind {
            Kind::Exec(card) => Answer::Exec(card.resolve_choice(
                session,
                request,
                choice,
                proof.ok_or("missing card proof")?,
            )),
            Kind::Slash => Answer::Slash(choice),
            Kind::Clarify(choices) => match option
                .strip_prefix('c')
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| choices.get(i))
            {
                Some(v) => Answer::Clarify(v.clone()),
                None => Answer::AwaitText {
                    literal: option == "other",
                },
            },
        };
        self.pending.remove(id);
        self.resolved.push_back(id.into());
        if self.resolved.len() > 256 {
            self.resolved.pop_front();
        }
        Ok(settle(answer))
    }
    pub fn expire(&mut self, now: f64) {
        self.pending
            .retain(|_, p| now.is_finite() && now < p.expires_at);
    }
}

pub struct PromptReply<'a> {
    pub id: &'a str,
    pub session: &'a str,
    pub request: &'a str,
    pub actor: &'a Actor,
    pub admitted: bool,
    pub option: &'a str,
    pub now: f64,
    pub proof: Option<&'a CardProof>,
}
