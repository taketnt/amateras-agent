//! Explicit, per-turn context. No process-wide user identity or model-supplied approver.
use super::{
    floors,
    gate::{Choice, Gate},
    preapproved,
    tool_policy::{Decision, Policy},
};
use crate::session_rules::tool_call_entries::canonical_name;
use rusqlite::Connection;
use serde_json::{json, Value};

#[derive(Default, Clone)]
pub struct ApprovalContext {
    pub session_key: String,
    pub platform: String,
    pub surface: String,
    pub requester_id: String,
    pub requester_name: String,
    pub chat_type: String,
    pub tool_call_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub origin: String,
    pub interactive: bool,
    pub approver_present: bool,
    pub cron: bool,
    pub single_query: bool,
}
impl ApprovalContext {
    pub fn gateway_approval_surface(&self) -> &'static str {
        if self.surface == "cli" {
            "cli"
        } else {
            "gateway"
        }
    }
    pub fn is_local_interactive_session(&self) -> bool {
        self.interactive && matches!(self.surface.as_str(), "cli" | "gui" | "tui" | "acp")
    }
    pub fn is_viewer_turn_with_approver(&self) -> bool {
        self.surface == "viewer" && self.approver_present
    }
    pub fn is_unwatched_local_turn(&self) -> bool {
        self.is_local_interactive_session() && !self.approver_present
    }
    pub fn is_api_turn_without_approver(&self) -> bool {
        self.platform == "api_server" && !self.approver_present
    }
    pub fn is_unattended_platform(&self) -> bool {
        matches!(
            self.platform.as_str(),
            "webhook" | "msgraph_webhook" | "api_server"
        )
    }
    pub fn is_unattended_turn(&self) -> bool {
        matches!(
            self.origin.as_str(),
            "kanban_wake" | "process_notification" | "delegation_result"
        )
    }
    pub fn no_user_can_answer(&self) -> bool {
        self.single_query
            || self.cron
            || self.is_unattended_turn()
            || self.is_unattended_platform()
            || !self.approver_present
            || self.session_key.trim().is_empty()
            || (!self.is_local_interactive_session()
                && !self.is_viewer_turn_with_approver()
                && self.platform.trim().is_empty())
    }
    pub fn is_gateway_approval_context(&self) -> bool {
        !self.cron
            && !self.is_unattended_platform()
            && self.gateway_approval_surface() == "gateway"
            && !self.platform.is_empty()
    }
    pub fn prompt_authority(&self, approvals: &Value) -> Value {
        json!({"requester_id":self.requester_id,"requester_name":self.requester_name,"chat_type":self.chat_type,
            "approvers":approvals.get("approvers").filter(|v|v.is_array()).cloned().unwrap_or_else(||json!([])),
            "approvers_only":approvals["approvers_only"].as_bool().unwrap_or(true)})
    }
}
pub fn normalize_approval_mode(v: &Value) -> &'static str {
    if v.as_bool() == Some(false) {
        return "off";
    }
    match v
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "off" => "off",
        "smart" => "smart",
        _ => "manual",
    }
}
pub fn approval_timeout(approvals: &Value, max_seconds: u64) -> u64 {
    let v = &approvals["timeout"];
    v.as_u64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .unwrap_or(300)
        .min(max_seconds)
}
pub fn format_approval_window(seconds: u64) -> String {
    let (n, unit) = if seconds > 0 && seconds % 3600 == 0 {
        (seconds / 3600, "hour")
    } else if seconds > 0 && seconds % 60 == 0 {
        (seconds / 60, "minute")
    } else {
        (seconds, "second")
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}
pub fn approval_timeout_notice_kwargs(seconds: u64) -> Value {
    json!({"waited":format_approval_window(seconds),"suggested":seconds.saturating_mul(3)})
}
pub fn binary_approval_mode(approvals: &Value, key: &str) -> &'static str {
    match approvals[key]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "approve" | "off" | "allow" | "yes" => "approve",
        _ => "deny",
    }
}
pub fn approval_transport_config(config: &Value) -> (String, Option<&'static str>) {
    let raw = &config["security"]["approval"];
    if !config.is_object() || (!raw.is_null() && !raw.is_object()) {
        return ("config-error".into(), None);
    }
    let transport = raw["transport"]
        .as_str()
        .unwrap_or("builtin")
        .trim()
        .to_ascii_lowercase();
    let fallback = raw["transport_fallback"]
        .as_str()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("builtin"))
        .then_some("builtin");
    (transport, fallback)
}

/// Construct one instance per authenticated session. The host supplies the
/// final tool arguments and a trusted prompt, never an LLM decision.
pub struct ScopedGate {
    gate: Gate,
    approvals: Value,
    session: String,
    allow_matches: Vec<(Option<String>, Policy)>,
}
impl ScopedGate {
    pub(crate) fn matches_session(&self, key: &str) -> bool {
        self.session == key
    }
    pub fn new(
        session: &str,
        approvals: &Value,
        prompt: impl FnMut(&str, &Value, bool) -> Choice + Send + 'static,
    ) -> Result<Self, &'static str> {
        if session.trim().is_empty() || session.trim() != session {
            return Err("missing approval session");
        }
        let tools = approvals.get("tools").ok_or("missing tool policy")?;
        let policy = Policy::parse(tools)?;
        let mut allow_matches = Vec::new();
        // The base evaluator defaults to Allow. Use a deny-valued mirror to
        // distinguish explicit matches from its no-rule fallback.
        for (pattern, choice) in tools.as_object().ok_or("invalid tool policy")? {
            if choice
                .as_str()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("allow"))
            {
                let field = pattern
                    .split_once('(')
                    .and_then(|(_, s)| s.split_once('='))
                    .map(|(k, _)| k.to_owned());
                allow_matches.push((field, Policy::parse(&json!({(pattern.clone()):"deny"}))?));
            }
        }
        Ok(Self {
            gate: Gate::new(policy, prompt),
            session: session.into(),
            allow_matches,
            approvals: approvals.clone(),
        })
    }
    pub fn with_storage(
        mut self,
        db: Connection,
        tenant: &str,
        user: &str,
        connection: &str,
    ) -> Result<Self, &'static str> {
        self.gate = self.gate.with_storage(db, tenant, user, connection)?;
        Ok(self)
    }
    pub fn revoke(&mut self, name: &str, args: &Value) -> Result<(), &'static str> {
        self.gate.revoke(name, args)
    }
    pub fn authorize(
        &mut self,
        ctx: &ApprovalContext,
        name: &str,
        args: &Value,
    ) -> Result<(), &'static str> {
        let name = canonical_name(name);
        if ctx.session_key != self.session || name.is_empty() || !args.is_object() {
            return Err("invalid approval scope or invocation");
        }
        let mut minimum = Decision::Allow;
        if let Some(cmd) = args.get("command") {
            floors::check_command(cmd.as_str().ok_or("unverifiable command")?, &self.approvals)?;
            if matches!(name, "terminal" | "shell" | "execute_command") {
                minimum = super::detection::patterns::classify(
                    cmd.as_str().ok_or("unverifiable command")?,
                );
            }
        } else if matches!(name, "terminal" | "shell" | "execute_command") {
            return Err("missing command");
        }
        match self.gate.policy.evaluate(name, args).max(minimum) {
            Decision::Deny => Err("tool denied by policy"),
            Decision::Allow => {
                let explicit = self.allow_matches.iter().any(|(field, mirror)| {
                    field.as_ref().is_none_or(|k| {
                        matches!(
                            args.get(k.as_str()),
                            Some(Value::String(_) | Value::Bool(_) | Value::Number(_))
                        )
                    }) && mirror.evaluate(name, args) == Decision::Deny
                });
                if !explicit {
                    return Err("no explicit tool approval");
                }
                Ok(())
            }
            Decision::Ask => {
                if self.gate.remembered(name, args)? {
                    return Ok(());
                }
                if preapproved::refuse(&self.session, "tool", name).is_some() {
                    return Err("preapproved actions only");
                }
                if ctx.no_user_can_answer() {
                    return Err("human approval unavailable");
                }
                self.gate.authorize_with_minimum(name, args, minimum)
            }
        }
    }
}

crate::hermes_cli::config::readers! {
    Config {
        approvals => {},
    }
    Cfg {
        transport,
        transport_fallback,
    }
}

pub fn lookup_unattended_turn_starters(key: &str) -> Option<&'static str> {
    match key {
        "kanban_wake" => Some("a Kanban notification"),
        "process_notification" => Some("a background process notification"),
        "delegation_result" => Some("a background delegation's result"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        transport || "builtin",
        transport_fallback || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        approvals => {},
    }
    ExecCtx {
        durable_approvals,
        live,
    }
}

crate::native::inputs::checks! {
    ExecCtx {
        has_durable_approvals ["durable_approvals"] truthy,
    }
}

crate::native::inputs::normalized! {
    Cfg {
        transport_fallback_strip_lower ["transport_fallback"] trim_lower true true => "",
        transport_strip_lower ["transport"] trim_lower true true => "builtin",
    }
}
