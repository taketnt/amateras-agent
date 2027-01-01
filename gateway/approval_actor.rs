//! Authorization of an already authenticated chat sender. Never build identities from model output.
use super::slash_access::{ids, ChatKind, SlashAccessPolicy};
use crate::approval::gate::Choice;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    platform: String,
    workspace: String,
    chat: String,
    kind: ChatKind,
}

fn valid(s: &str) -> bool {
    !s.is_empty() && s != "*" && s.trim() == s && !s.chars().any(char::is_control)
}

impl Scope {
    pub fn new(
        platform: &str,
        workspace: &str,
        chat: &str,
        kind: ChatKind,
    ) -> Result<Self, &'static str> {
        if ![platform, workspace, chat].into_iter().all(valid) {
            return Err("missing or invalid chat scope");
        }
        Ok(Self {
            platform: platform.into(),
            workspace: workspace.into(),
            chat: chat.into(),
            kind,
        })
    }
    /// The adapter must verify the sender and workspace before calling this method.
    pub fn sender(&self, id: &str) -> Result<Actor, &'static str> {
        if !valid(id) {
            return Err("missing or invalid sender");
        }
        Ok(Actor {
            scope: self.clone(),
            user: id.into(),
        })
    }
}

#[derive(Clone)]
pub struct Actor {
    scope: Scope,
    user: String,
}

impl Actor {
    // The loopback adapter represents one authenticated operator per process.
    pub(crate) fn local_operator() -> Self {
        Self {
            scope: Scope {
                platform: "api".into(),
                workspace: "local".into(),
                chat: "runs".into(),
                kind: ChatKind::Direct,
            },
            user: "operator".into(),
        }
    }
}

#[derive(Clone)]
pub struct Authority {
    scope: Scope,
    requester: Option<String>,
    approvers: HashSet<String>,
    listed_only: bool,
    commands: SlashAccessPolicy,
}

impl Authority {
    /// Snapshot chat permissions at request creation. An absent requester is valid
    /// for a merged turn. An explicit empty approver list narrows access.
    pub fn new(
        scope: Scope,
        requester: Option<&str>,
        approvals: &Value,
        extra: &Value,
    ) -> Result<Self, &'static str> {
        if !approvals.is_object() || requester.is_some_and(|id| !valid(id)) {
            return Err("invalid approval authority");
        }
        let approvers = match approvals.get("approvers") {
            None => HashSet::from(["*".into()]),
            Some(v) => ids(v)?,
        };
        let listed_only = match approvals.get("approvers_only") {
            None => false,
            Some(Value::Bool(b)) => *b,
            _ => return Err("invalid approvers_only"),
        };
        let commands = SlashAccessPolicy::from_extra(extra, scope.kind)?;
        Ok(Self {
            scope,
            requester: requester.map(str::to_owned),
            approvers,
            listed_only,
            commands,
        })
    }
    pub fn requester_only(actor: &Actor) -> Self {
        Self {
            scope: actor.scope.clone(),
            requester: Some(actor.user.clone()),
            approvers: HashSet::new(),
            listed_only: false,
            commands: SlashAccessPolicy::default(),
        }
    }
    pub fn is_request_scoped(&self) -> bool {
        self.scope.kind == ChatKind::Group && (self.listed_only || !self.approvers.contains("*"))
    }
    pub fn may_answer(&self, actor: &Actor, choice: Choice, admitted: bool) -> bool {
        if self.scope != actor.scope {
            return false;
        }
        let user = &actor.user;
        let deny = choice == Choice::Deny;
        let wildcard = self.approvers.contains("*");
        let admin = self.commands.listed_admin(user);
        let listed = self.approvers.contains(user);
        if self.listed_only {
            return (deny && admitted) || admin || (!wildcard && listed);
        }
        if wildcard {
            if !self
                .commands
                .can_run(user, if deny { "deny" } else { "approve" })
            {
                return false;
            }
            if admitted {
                return true;
            }
        }
        admin || listed || self.requester.as_ref() == Some(user)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        approvers_only,
        request_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pending {
        command || "",
        confirm_id,
    }
}

crate::native::inputs::checks! {
    Entry {
        approvers_only_is_true ["approvers_only"] eq => true,
    }
}
