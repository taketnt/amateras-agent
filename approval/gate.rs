//! One gate per live session. The host supplies identity, policy and a trusted human UI.
use super::tool_policy::{Decision, Policy};
use crate::session_rules::tool_call_entries::canonical_name;
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Once,
    Session,
    Always,
    Deny,
}

type Prompt = Box<dyn FnMut(&str, &Value, bool) -> Choice + Send>;

#[derive(Default)]
pub struct Gate {
    pub policy: Policy,
    prompt: Option<Prompt>,
    session: HashSet<[u8; 32]>,
    durable: Option<(Connection, [String; 3])>,
}

impl Gate {
    /// The callback must not be connected to the model's response stream.
    pub fn new(
        policy: Policy,
        prompt: impl FnMut(&str, &Value, bool) -> Choice + Send + 'static,
    ) -> Self {
        Self {
            policy,
            prompt: Some(Box::new(prompt)),
            ..Self::default()
        }
    }

    /// Use a dedicated, access-controlled local database. Without one, Always is disabled.
    pub fn with_storage(
        mut self,
        db: Connection,
        tenant: &str,
        user: &str,
        connection: &str,
    ) -> Result<Self, &'static str> {
        let identity = [tenant, user, connection];
        if identity.iter().any(|s| s.trim().is_empty()) {
            return Err("missing approval scope");
        }
        db.execute(
            "CREATE TABLE IF NOT EXISTS tool_grants (digest BLOB PRIMARY KEY NOT NULL)",
            [],
        )
        .map_err(|_| "approval storage unavailable")?;
        self.durable = Some((db, identity.map(str::to_owned)));
        self.session.clear();
        Ok(self)
    }

    fn key(&self, name: &str, args: &Value) -> Result<[u8; 32], &'static str> {
        let scope = self.durable.as_ref().map(|(_, scope)| scope);
        let data = serde_json::to_vec(&("amateras.tool.v1", scope, canonical_name(name), args))
            .map_err(|_| "invalid invocation")?;
        Ok(Sha256::digest(data).into())
    }

    pub fn revoke(&mut self, name: &str, args: &Value) -> Result<(), &'static str> {
        let key = self.key(name, args)?;
        self.session.remove(&key);
        if let Some((db, _)) = &self.durable {
            db.execute("DELETE FROM tool_grants WHERE digest=?1", [key.as_slice()])
                .map_err(|_| "approval revocation failed")?;
        }
        Ok(())
    }

    fn lookup(&self, key: &[u8; 32]) -> Result<bool, &'static str> {
        if self.session.contains(key) {
            return Ok(true);
        }
        let Some((db, _)) = &self.durable else {
            return Ok(false);
        };
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM tool_grants WHERE digest=?1)",
            [key.as_slice()],
            |r| r.get(0),
        )
        .map_err(|_| "approval lookup failed")
    }
    /// Check a previously granted invocation without presenting a prompt.
    pub fn remembered(&self, name: &str, args: &Value) -> Result<bool, &'static str> {
        let name = canonical_name(name);
        if name.is_empty() || !args.is_object() {
            return Err("invalid invocation");
        }
        if self.policy.evaluate(name, args) == Decision::Deny {
            return Ok(false);
        }
        self.lookup(&self.key(name, args)?)
    }
    pub fn authorize(&mut self, name: &str, args: &Value) -> Result<(), &'static str> {
        let name = canonical_name(name);
        if name.is_empty() || !args.is_object() {
            return Err("invalid invocation");
        }
        self.authorize_with_minimum(name, args, Decision::Allow)
    }
    pub(crate) fn authorize_with_minimum(
        &mut self,
        name: &str,
        args: &Value,
        minimum: Decision,
    ) -> Result<(), &'static str> {
        match self.policy.evaluate(name, args).max(minimum) {
            Decision::Allow => return Ok(()),
            Decision::Deny => return Err("tool denied by policy"),
            Decision::Ask => {}
        }
        let key = self.key(name, args)?;
        if self.lookup(&key)? {
            return Ok(());
        }
        let ask = self.prompt.as_mut().ok_or("human approval required")?;
        match ask(name, args, self.durable.is_some()) {
            Choice::Deny => return Err("approval refused"),
            Choice::Once => {}
            Choice::Session => {
                self.session.insert(key);
            }
            Choice::Always => {
                let (db, _) = self.durable.as_ref().ok_or("permanent approval disabled")?;
                db.execute(
                    "INSERT OR REPLACE INTO tool_grants(digest) VALUES (?1)",
                    [key.as_slice()],
                )
                .map_err(|_| "approval write failed")?;
            }
        }
        Ok(())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_YOLO_MODE", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Unattended {
        name: String,
        cfg_key: String,
        clause: String,
        scope: String,
        trust: String,
        person_asked: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct GateSpec {
        noun: String,
        transport: bool,
        user_approved: bool,
        redact_cli: bool,
        pending_keys: bool,
        notify_failed: String,
        gateway_refused: String,
        transport_denied: String,
        cli_timeout: String,
        cli_denied: String,
        smart_log: String,
    }
}

pub fn matches_consent_answers(value: &str) -> bool {
    matches!(value, "once" | "session" | "always")
}

pub fn matches_user_summary_outcomes(value: &str) -> bool {
    matches!(
        value,
        "denied" | "timeout" | "notify_failed" | "cancelled" | "blocked" | "preapproved"
    )
}

pub fn matches_user_summary_nouns(value: &str) -> bool {
    matches!(value, "command" | "code" | "action")
}

pub fn lookup_choice_aliases(key: &str) -> Option<&'static str> {
    match key {
        "approve" | "approved" | "allow" => Some("once"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        name || "",
        summary || "",
    }
}

pub const DENIAL_TALLY_MAX_SESSIONS: usize = 256;

crate::native::inputs::required! {
    Ask {
        session_key,
    }
    Decision {
        cancelled,
        choice,
        resolved,
    }
    Effective {
        command_allowlist,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Effective {
        command_allowlist ["command_allowlist"],
    }
    Fmt {
        reason ["reason"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Decision {
        cancelled,
        include,
        notify_failed,
        reason,
    }
}

crate::native::inputs::edits! {
    Fmt {
        pop_deny_reason remove ["deny_reason"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_command_allowlist ["command_allowlist"],
    }
    Data {
        set_boundary ["boundary"],
        set_runs_on ["runs_on"],
        set_smart_denied ["smart_denied"] => true,
    }
    Result {
        set_include ["include"],
    }
}

crate::native::inputs::checks! {
    Decision {
        has_cancelled ["cancelled"] truthy,
        has_notify_failed ["notify_failed"] truthy,
    }
}
