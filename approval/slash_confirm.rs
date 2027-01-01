//! Typed confirmations consume one pending request from its original session.
use super::gate::Choice;
use crate::gateway::approval_actor::{Actor, Authority};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
pub const DEFAULT_TIMEOUT_SECONDS: u64 = 300;
pub const MCP_RELOAD_GATE: &str = "mcp_reload_confirm";
pub const MCP_RELOAD_CONFIRM_MESSAGE: &str =
    "/reload mcp invalidates the prompt cache. Reply /reload mcp now or /reload mcp always.";
pub fn approval_input_words(default: &str, localized: &str) -> Vec<String> {
    let mut words = Vec::new();
    for raw in [default, localized] {
        for w in raw.split(',').map(|s| s.trim().to_lowercase()) {
            if !w.is_empty() && !words.contains(&w) {
                words.push(w);
            }
        }
    }
    words
}
pub fn typed_choice(raw: &str, allowed: Option<&[&str]>) -> Option<String> {
    let s = raw.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    if let Some(options) = allowed {
        if options.contains(&s.as_str()) {
            return Some(s);
        }
        if s.bytes().all(|b| b.is_ascii_digit()) {
            return options
                .get(s.parse::<usize>().ok()?.checked_sub(1)?)
                .map(|v| (*v).to_owned());
        }
    }
    let key = match s.as_str() {
        "approve" | "approve once" | "once" | "yes" | "y" | "ok" | "confirm" | "承認"
        | "一度だけ承認" | "一度だけ" | "今回のみ" | "はい" | "確認" => "once",
        "always" | "always approve" | "remember" | "常に" | "常に承認" | "記憶" => "always",
        "cancel" | "nevermind" | "no" | "n" | "deny" | "キャンセル" | "やめる" | "いいえ"
        | "拒否" => "cancel",
        _ => return None,
    };
    allowed
        .is_none_or(|a| a.contains(&key))
        .then(|| key.to_owned())
}
pub fn gate_on(config: &Value, key: &str) -> bool {
    config["approvals"][key].as_bool().unwrap_or(true)
}
pub fn mcp_reload_choice(params: &Value) -> Option<String> {
    if params["always"] == true {
        return Some("always".into());
    }
    if params["confirm"] == true {
        return Some("once".into());
    }
    let s = params["answer"].as_str()?;
    if s.trim().eq_ignore_ascii_case("now") {
        Some("once".into())
    } else {
        typed_choice(s, None)
    }
}
pub fn mcp_reload_refusal(choice: Option<&str>, config: &Value) -> Option<Value> {
    match choice {
        Some("cancel") => Some(json!({"status":"cancelled","message":"MCP reload cancelled"})),
        Some("once" | "always") => None,
        None if !gate_on(config, MCP_RELOAD_GATE) => None,
        _ => Some(json!({"status":"confirm_required","message":MCP_RELOAD_CONFIRM_MESSAGE})),
    }
}
pub fn mcp_reload_opt_out(
    choice: Option<&str>,
    save: impl FnOnce(&str, bool) -> bool,
) -> (bool, &'static str) {
    if choice != Some("always") {
        return (false, "");
    }
    if save("approvals.mcp_reload_confirm", false) {
        (true, "MCP reload confirmation disabled")
    } else {
        (false, "Unable to save preference")
    }
}
struct Confirm {
    command: String,
    id: String,
    authority: Authority,
    created: Instant,
}
#[derive(Default)]
pub struct SlashConfirm {
    pending: HashMap<String, Confirm>,
}
impl SlashConfirm {
    pub fn register(&mut self, key: &str, id: &str, command: &str, authority: Authority) -> bool {
        if [key, id, command].iter().any(|s| s.trim().is_empty()) {
            return false;
        }
        self.pending.insert(
            key.into(),
            Confirm {
                command: command.into(),
                id: id.into(),
                authority,
                created: Instant::now(),
            },
        );
        true
    }
    pub fn get_pending(&self, key: &str) -> Option<(&str, &str)> {
        let c = self.pending.get(key)?;
        Some((&c.id, &c.command))
    }
    pub fn clear(&mut self, key: &str, id: Option<&str>, timeout: Duration) -> bool {
        if id.is_some_and(|id| self.pending.get(key).is_none_or(|c| c.id != id)) {
            return false;
        }
        self.pending
            .remove(key)
            .is_some_and(|c| c.created.elapsed() < timeout)
    }
    pub fn clear_if_stale(&mut self, key: &str, timeout: Duration) -> bool {
        if self
            .pending
            .get(key)
            .is_some_and(|c| c.created.elapsed() >= timeout)
        {
            self.pending.remove(key);
            return true;
        }
        false
    }
    /// Return a verified action for the host to dispatch after dropping its registry lock.
    pub fn resolve(
        &mut self,
        key: &str,
        id: &str,
        actor: &Actor,
        choice: Choice,
        timeout: Duration,
    ) -> Option<(String, Choice)> {
        let c = self.pending.get(key)?;
        if c.id != id || choice == Choice::Session || !c.authority.may_answer(actor, choice, true) {
            return None;
        }
        let c = self.pending.remove(key)?;
        (c.created.elapsed() < timeout).then_some((c.command, choice))
    }
}

crate::hermes_cli::config::readers! {
    Config {
        approvals,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        confirm_id,
        created_at => 0,
        handler,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Params {
        always,
        answer,
        confirm,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        approvals,
    }
}

crate::native::inputs::checks! {
    Params {
        always_is_true ["always"] eq => true,
        confirm_is_true ["confirm"] eq => true,
    }
}
