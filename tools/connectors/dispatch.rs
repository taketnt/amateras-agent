//! Ordered dispatch through a caller-owned adapter. No URLs, credentials or transport discovery.
use super::{
    data_use::SessionDataUse,
    dispatch_facts::{collect_dispatch_facts, Collector, DispatchFacts},
    effects::{parse_connector_name, Accounts, ApprovalSnapshot},
};
use crate::{
    approval::context::{ApprovalContext, ScopedGate},
    tools::mcp::transport::sensitive_arguments,
};
use serde_json::{json, Value};
pub const MAX_CALLS_PER_DISPATCH: usize = 10;
pub const REPLAY_STOPPED_CODE: &str = "OUTCOME_UNKNOWN";
pub trait LocalAdapter {
    fn enabled(&self, profile: &str, name: &str) -> bool;
    fn interrupted(&self) -> bool;
    /// Validate the final arguments and public output against the host's disclosure policy.
    fn permits(&self, profile: &str, name: &str, args: &Value) -> bool;
    fn current_account(&self, profile: &str, name: &str, args: &Value) -> Option<String>;
    /// Atomically match the approved account before the operation or refuse.
    fn call(
        &mut self,
        ctx: &ApprovalContext,
        name: &str,
        args: &Value,
        approved_account: &str,
    ) -> Result<Value, &'static str>;
}
pub struct Dispatch<'a> {
    pub accounts: &'a mut Accounts,
    pub gate: &'a mut ScopedGate,
    pub data: &'a mut SessionDataUse,
    pub adapter: &'a mut dyn LocalAdapter,
}
fn eligible(name: &str) -> bool {
    parse_connector_name(name).is_some_and(|(slug, _)| {
        matches!(
            slug,
            "slack" | "msteams" | "teams" | "googlechat" | "google_chat" | "line" | "a2a"
        )
    })
}
fn failure(code: &str, message: &str) -> Value {
    json!({"error":{"code":code,"message":message}})
}
fn observe(name: &str, entry: &Value, facts: &mut Collector<'_>) {
    facts.data.record_data_use(
        entry["data_use"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from),
    );
    if entry["untrusted"] == true {
        facts.record_untrusted(name);
    }
    if entry["error"]["code"] == REPLAY_STOPPED_CODE {
        facts.record_effect_unknown(name);
    }
}
impl Dispatch<'_> {
    pub fn dispatch_connector_call(
        &mut self,
        ctx: &ApprovalContext,
        name: &str,
        args: &Value,
    ) -> Result<(Value, DispatchFacts), &'static str> {
        let profile = self.accounts.profile();
        if profile.trim().is_empty()
            || !eligible(name)
            || !args.is_object()
            || sensitive_arguments(args)
            || args.get("_approval").is_some()
            || !self.adapter.enabled(profile, name)
            || !self.adapter.permits(profile, name, args)
        {
            return Err("connector request refused");
        }
        if self.adapter.interrupted() {
            return Err("interrupted");
        }
        let snapshot = ApprovalSnapshot::capture(self.accounts, name, args);
        let account = self
            .adapter
            .current_account(profile, name, args)
            .filter(|s| !s.trim().is_empty())
            .ok_or("missing account")?;
        if snapshot
            .as_ref()
            .and_then(|s| s.effect().account.as_ref())
            .is_some_and(|a| a != &account)
        {
            return Err("account mismatch");
        }
        let mut scoped = args.clone();
        scoped["_approval"] = json!({"profile":profile,"effect":snapshot.as_ref().map(|s|s.effect().to_wire()),
            "account_scope":snapshot.as_ref().map(|s|s.effect().decision_scope()),"account":account});
        if !snapshot.as_ref().is_some_and(|s| s.effect().reusable()) {
            if ctx.tool_call_id.trim().is_empty() {
                return Err("missing call id");
            }
            scoped["_approval"]["once"] = json!([ctx.turn_id, ctx.tool_call_id]);
        }
        self.gate.authorize(ctx, name, &scoped)?;
        if snapshot
            .as_ref()
            .is_some_and(|s| s.changed_by(self.accounts, args))
            || !self.adapter.enabled(profile, name)
            || !self.adapter.permits(profile, name, args)
        {
            return Err("connector approval stale");
        }
        if self.adapter.current_account(profile, name, args).as_ref() != Some(&account) {
            return Err("account changed");
        }
        if self.adapter.interrupted() {
            return Err("interrupted");
        }
        let order = self.accounts.account_report_order();
        let mut collector = collect_dispatch_facts(self.data);
        let entry = self
            .adapter
            .call(ctx, name, args, &account)
            .unwrap_or_else(|_| failure(REPLAY_STOPPED_CODE, "connector outcome unknown"));
        observe(name, &entry, &mut collector);
        if !entry.is_object()
            || sensitive_arguments(&entry)
            || entry.get("response").is_none() && entry.get("error").is_none()
        {
            collector.record_effect_unknown(name);
            return Ok((
                failure(REPLAY_STOPPED_CODE, "invalid or private connector response"),
                collector.snapshot(),
            ));
        }
        if entry["account"].as_str().is_some_and(|v| v != account) {
            collector.record_effect_unknown(name);
            return Ok((
                failure(REPLAY_STOPPED_CODE, "unexpected account"),
                collector.snapshot(),
            ));
        }
        let account = entry["account"].as_str();
        if entry["account_unreported"] != true {
            self.accounts.remember_account(name, args, account, order);
        }
        if snapshot.as_ref().is_some_and(|s| s.report_refusal(account)) {
            collector.record_effect_unknown(name);
            return Ok((
                failure(REPLAY_STOPPED_CODE, "account changed, do not replay"),
                collector.snapshot(),
            ));
        }
        let mut result = json!({});
        for k in ["response", "error", "account"] {
            if let Some(v) = entry.get(k) {
                result[k] = v.clone();
            }
        }
        Ok((result, collector.snapshot()))
    }
    pub fn dispatch_connector_batch(
        &mut self,
        ctx: &ApprovalContext,
        calls: &[Value],
    ) -> Result<(Value, Vec<DispatchFacts>), &'static str> {
        if calls.len() > MAX_CALLS_PER_DISPATCH {
            return Err("at most ten calls per batch");
        }
        if calls
            .iter()
            .any(|v| !v["name"].as_str().is_some_and(eligible))
        {
            return Err("local or unsupported calls cannot be batched");
        }
        let mut entries = vec![];
        let mut facts = vec![];
        let mut failed = 0;
        let mut stopped = false;
        for (i, call) in calls.iter().enumerate() {
            let name = call["name"].as_str().ok_or("missing name")?;
            let mut context = ctx.clone();
            if !ctx.tool_call_id.is_empty() {
                context.tool_call_id = format!("{}#{i}", ctx.tool_call_id);
            }
            stopped |= self.adapter.interrupted();
            let outcome = if stopped {
                Err("interrupted")
            } else {
                self.dispatch_connector_call(&context, name, &call["arguments"])
            };
            let (mut entry, fact) = match outcome {
                Ok(v) => v,
                Err("interrupted") => {
                    stopped = true;
                    (
                        failure("INTERRUPTED", "Stopped before the call was made."),
                        DispatchFacts::default(),
                    )
                }
                Err(e) => (failure("TOOL_ERROR", e), DispatchFacts::default()),
            };
            if let Some(err) = entry.get("error") {
                failed += 1;
                if !err.is_object() {
                    entry["error"] = json!({"code":"TOOL_ERROR","message":err});
                }
            }
            entry["index"] = json!(i);
            entry["name"] = json!(name);
            entries.push(entry);
            facts.push(fact);
        }
        Ok((
            json!({"results":entries,"success_count":calls.len()-failed,"error_count":failed,"total_count":calls.len()}),
            facts,
        ))
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        account,
        data_use,
        error,
        untrusted,
    }
    Error {
        code,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        account,
    }
}

crate::native::inputs::required! {
    Value {
        account,
        error,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Value {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Miss {
        account,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_account ["account"],
        set_error ["error"],
        set_response ["response"],
    }
}

crate::native::inputs::checks! {
    Entry {
        has_untrusted ["untrusted"] truthy,
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn connector_outcome() {
        let name = "connectors__slack__read";
        assert!(eligible(name));
        assert!(!eligible("connectors__other__read"));
        assert!(!eligible("local"));
        let mut session = SessionDataUse::default();
        let mut collector = collect_dispatch_facts(&mut session);
        observe(
            name,
            &json!({"untrusted":true,"data_use":["private"],"error":{"code":REPLAY_STOPPED_CODE}}),
            &mut collector,
        );
        let facts = collector.snapshot();
        assert_eq!(facts.effect_disposition, Some("unknown"));
        assert_eq!(facts.untrusted_source.as_deref(), Some(name));
        assert!(facts.data_use.contains("private"));
    }
}
