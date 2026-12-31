//! Bind compatibility requests to the original session and execution generation.
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Default)]
pub struct Prompts {
    pending: BTreeMap<String, (String, u64, &'static str)>,
    sequence: u64,
}
impl Prompts {
    pub fn event(&mut self, params: &Value) -> Option<Value> {
        let session = params["session_id"].as_str()?;
        let payload = &params["payload"];
        let generation = payload["execution_generation"]
            .as_u64()
            .or_else(|| params["execution_generation"].as_u64())?;
        let id = payload["prompt_id"].as_str()?;
        if session.is_empty() || id.is_empty() || id.len() > 512 {
            return None;
        }
        let kind = match params["type"].as_str()? {
            "approval.request" => "approval",
            "clarify.request" => "clarify",
            event @ ("approval.settled" | "clarify.settled") => {
                let (owner, current, kind) = self.pending.get(id)?;
                if session == owner
                    && generation == *current
                    && event.strip_suffix(".settled") == Some(*kind)
                {
                    self.pending.remove(id);
                }
                return None;
            }
            _ => return None,
        };
        if self.pending.len() >= 256 || self.pending.contains_key(id) {
            return None;
        }
        let mut args = json!({"session_id":session});
        if kind == "approval" {
            args["request_id"] = id.into();
            for name in [
                "command",
                "description",
                "choices",
                "timeout_s",
                "edit",
                "effect",
            ] {
                if let Some(v) = payload.get(name) {
                    args[name] = v.clone()
                }
            }
        } else {
            args["questions"] = json!([{"qid":id,"question":payload["question"],"choices":payload["choices"],"multi_select":payload["multi_select"].as_bool().unwrap_or(false)}])
        }
        self.pending
            .insert(id.into(), (session.into(), generation, kind));
        Some(json!({"jsonrpc":"2.0","id":format!("relay-prompt-{id}"),"method":kind,"params":args}))
    }
    pub fn respond(
        &mut self,
        request: &str,
        session: &str,
        generation: u64,
        answer: &Value,
    ) -> Option<Value> {
        let id = request.strip_prefix("relay-prompt-")?;
        let (owner, current, kind) = self.pending.get(id)?;
        if owner != session || *current != generation {
            return None;
        }
        let mut params =
            json!({"session_id":session,"execution_generation":generation,"prompt_id":id});
        let method = if *kind == "approval" {
            params["choice"] = answer["choice"].as_str().unwrap_or("deny").into();
            if answer["include"].is_array() {
                params["include"] = answer["include"].clone()
            }
            "approval.respond"
        } else {
            params["answer"] = answer["answer"].as_str()?.into();
            "clarify.respond"
        };
        self.sequence = self.sequence.checked_add(1)?;
        self.pending.remove(id);
        Some(
            json!({"jsonrpc":"2.0","method":method,"params":params,"id":format!("relay-answer-{}",self.sequence)}),
        )
    }
}
