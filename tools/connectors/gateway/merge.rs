use super::{
    errors::{opt_str, render_connection_required, uncertain_outcome, Surface},
    names::{is_connector_name, parse_connector_name},
};
use serde_json::{json, Value};

pub const REFUSED_SEND: &str = "refused";
pub const UNANSWERED_SEND: &str = "unanswered";
pub const ACCOUNT_UNREPORTED: &str = "account_unreported";
#[derive(Debug, Clone)]
pub struct PlannedCall {
    pub position: usize,
    pub name: String,
    pub connector: String,
    pub tool: String,
    pub arguments: Value,
}
#[derive(Default, Debug, Clone)]
pub struct CallTrace {
    pub earlier_may_have_run: bool,
    pub final_unresolved: bool,
    pub account_unreported: Option<String>,
    pub staging_answered: bool,
}
impl CallTrace {
    pub fn may_have_run(&self) -> bool {
        self.earlier_may_have_run || self.final_unresolved
    }
}
#[derive(Default, Debug)]
pub struct Partition {
    pub local: Vec<(usize, Value)>,
    pub remote: Vec<PlannedCall>,
    pub errors: Vec<Value>,
}
pub fn error_entry(position: usize, name: &str, code: &str, message: &str) -> Value {
    json!({"index":position,"name":name,"error":{"code":code,"message":message}})
}
pub fn partition_calls(calls: &[Value]) -> Partition {
    let mut p = Partition::default();
    for (position, c) in calls.iter().enumerate() {
        let name = c["name"].as_str().unwrap_or("");
        if let Some(n) = parse_connector_name(name) {
            p.remote.push(PlannedCall {
                position,
                name: name.into(),
                connector: n.connector.into(),
                tool: n.tool.into(),
                arguments: if c["arguments"].is_object() {
                    c["arguments"].clone()
                } else {
                    json!({})
                },
            });
        } else if is_connector_name(name) {
            p.errors.push(error_entry(
                position,
                name,
                "TOOL_NOT_FOUND",
                "Malformed connector tool name; expected connectors__<connector>__{tool}.",
            ));
        } else {
            p.local
                .push((position, if c.is_object() { c.clone() } else { json!({}) }));
        }
    }
    p
}
pub fn render_remote_entry(planned: &PlannedCall, remote: &Value, surface: Surface) -> Value {
    let mut entry = json!({"index":planned.position,"name":planned.name});
    if let Some(account) = opt_str(&remote["account"]) {
        entry["account"] = json!(account);
    }
    let e = &remote["error"];
    if !e.is_object() {
        entry["response"] = remote.get("notice").unwrap_or(&remote["data"]).clone();
        let usage = &remote["data_use"];
        if let Some(a) = usage
            .as_array()
            .or_else(|| usage["requires"].as_array())
            .filter(|a| !a.is_empty())
        {
            entry["data_use"] = json!(a);
        }
        if remote["untrusted"] == true {
            entry["untrusted"] = json!(true);
        }
        return entry;
    }
    let code = opt_str(&e["code"]).unwrap_or("PROVIDER_ERROR");
    let message = opt_str(&e["message"]).unwrap_or("The gateway reported an error.");
    let mut payload = if matches!(code, "CONNECTION_REQUIRED" | "CONNECTION_EXPIRED") {
        let mut p = render_connection_required(
            code,
            opt_str(&e["connector"]).unwrap_or(&planned.connector),
            message,
            surface,
        );
        if let Some(id) = opt_str(&e["connection_id"]) {
            p["connection_id"] = json!(id);
        }
        p
    } else {
        let mut p = json!({"code":code,"message":message});
        for k in ["hint", "connector"] {
            if let Some(s) = opt_str(&e[k]) {
                p[k] = json!(s);
            }
        }
        if e["details"].as_object().is_some_and(|m| !m.is_empty()) {
            p["details"] = e["details"].clone();
        }
        p
    };
    if let Some(s) = opt_str(&e["family"]) {
        payload["family"] = json!(s);
    }
    entry["error"] = payload;
    entry
}
pub fn settle(mut entry: Value, trace: &CallTrace, surface: Surface) -> Value {
    if trace.may_have_run() && entry["error"].is_object() {
        entry["error"] = uncertain_outcome(&entry["error"], surface, trace.final_unresolved);
    }
    if let Some(reason) = &trace.account_unreported {
        entry[ACCOUNT_UNREPORTED] = json!(reason);
    }
    entry
}
pub fn splice_remote_results(
    plans: &[PlannedCall],
    results: &[Value],
    surface: Surface,
) -> Vec<Value> {
    plans
        .iter()
        .enumerate()
        .map(|(i, p)| match results.get(i).filter(|v| v.is_object()) {
            Some(v) => render_remote_entry(p, v, surface),
            None => error_entry(
                p.position,
                &p.name,
                "PROVIDER_ERROR",
                "The gateway returned no result for this call.",
            ),
        })
        .collect()
}
pub fn fill_remote_failure(plans: &[PlannedCall], message: &str, code: &str) -> Vec<Value> {
    plans
        .iter()
        .map(|p| error_entry(p.position, &p.name, code, message))
        .collect()
}
pub fn assemble_results(total: usize, groups: &[&[Value]]) -> Value {
    let mut slots = vec![None; total];
    for group in groups {
        for entry in *group {
            if let Some(slot) = entry["index"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|i| slots.get_mut(i))
            {
                slot.get_or_insert(entry);
            }
        }
    }
    let results: Vec<_> = slots
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            v.cloned().unwrap_or_else(|| {
                error_entry(
                    i,
                    "",
                    "PROVIDER_ERROR",
                    "No result was produced for this call.",
                )
            })
        })
        .collect();
    let errors = results.iter().filter(|v| v.get("error").is_some()).count();
    json!({"results":results,"success_count":total-errors,"error_count":errors,"total_count":total})
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    PlannedCall {
        position,
        name,
        connector,
        tool,
        arguments,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    CallTrace {
        earlier_may_have_run => false,
        final_unresolved => false,
        account_unreported => null,
        staging_answered => false,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        arguments,
        name,
    }
    Entry {
        error,
        index,
    }
    Error {
        code || "PROVIDER_ERROR",
        connect_url,
        connection_id,
        connector,
        details,
        family,
        hint,
        message || "The gateway reported an error.",
    }
}

crate::native::inputs::required! {
    Remote {
        data_use,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Entry {
        index_field ["index"],
    }
    Remote {
        account,
        data,
        data_use,
        error,
        untrusted,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_account ["account"],
        set_data_use ["data_use"],
        set_error ["error"],
        set_untrusted ["untrusted"] => true,
    }
    Payload {
        set_connection_id ["connection_id"],
        set_connector ["connector"],
        set_details ["details"],
        set_family ["family"],
        set_hint ["hint"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_slots_and_unknown_effects() {
        let p = partition_calls(&[
            json!({"name":"local"}),
            json!({"name":"connectors__x__a"}),
            json!({"name":"connectors__execute"}),
        ]);
        assert_eq!((p.local.len(), p.remote.len(), p.errors.len()), (1, 1, 1));
        let entries = splice_remote_results(&p.remote, &[], Surface::Local);
        let out = assemble_results(
            3,
            &[&entries, &p.errors, &[json!({"index":1,"response":1})]],
        );
        assert_eq!(out["error_count"], 3);
        let x = settle(
            entries[0].clone(),
            &CallTrace {
                final_unresolved: true,
                ..Default::default()
            },
            Surface::Local,
        );
        assert_eq!(x["error"]["code"], "OUTCOME_UNKNOWN");
    }
}
