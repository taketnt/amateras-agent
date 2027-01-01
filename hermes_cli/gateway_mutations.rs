//! Session mutations retain CAS fences and request identity across ambiguous replies.
use crate::agent::compaction::conversation_compression_manual::{
    parse_compress_args, AGGRESSIVE_UNSUPPORTED,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Key = (String, String, Option<String>);
type Confirm<'a> = &'a mut dyn FnMut(&Value) -> Result<bool, String>;

pub trait Client {
    fn authorize(&self, session: &str, operation: &str) -> bool;
    fn request_id(&mut self) -> String;
    fn rpc(
        &mut self,
        method: &str,
        params: &Value,
        timeout_secs: Option<u64>,
    ) -> Result<Value, String>;
}

pub enum Payload<'a> {
    Fixed(&'a Value),
    Derived(&'a dyn Fn(&Value) -> Option<Value>),
}

fn key(session: &str, operation: &str, payload: &Payload<'_>) -> Key {
    let serialized = match payload {
        Payload::Fixed(value) => Some(value.to_string()),
        Payload::Derived(_) => None,
    };
    (session.into(), operation.into(), serialized)
}

pub struct PreparedMutations {
    pending: BTreeMap<Key, (Value, Option<Value>)>,
    pub timeouts: BTreeMap<String, u64>,
}

impl Default for PreparedMutations {
    fn default() -> Self {
        Self {
            pending: BTreeMap::new(),
            timeouts: BTreeMap::from([("compress".into(), 660)]),
        }
    }
}

impl PreparedMutations {
    pub fn retire(&mut self, session: &str) {
        self.pending.retain(|k, _| k.0 != session);
    }

    pub fn acknowledge(&mut self, session: &str, operation: &str, payload: Payload<'_>) {
        self.pending.remove(&key(session, operation, &payload));
    }

    pub fn apply(
        &mut self,
        client: &mut impl Client,
        session: &str,
        operation: &str,
        payload: Payload<'_>,
        mut confirm: Option<Confirm<'_>>,
    ) -> Result<Value, String> {
        if !client.authorize(session, operation) {
            self.retire(session);
            return Err("permission_denied".into());
        }
        let k = key(session, operation, &payload);
        self.pending.retain(|old, _| old.0 != session || old == &k);
        let mut params = match self.pending.remove(&k) {
            Some((_, Some(result))) => return Ok(result),
            Some((params, None)) => params,
            None => {
                let snapshot =
                    client.rpc("session.resume", &json!({"session_id":session}), None)?;
                let body = match payload {
                    Payload::Fixed(v) => Some(v.clone()),
                    Payload::Derived(f) => f(&snapshot),
                };
                let Some(body) = body.filter(|v| !v.is_null()) else {
                    return Ok(
                        json!({"status":"nothing","session_id":session,"operation":operation}),
                    );
                };
                if !body.is_object() || snapshot["revision"].is_null() {
                    return Err("invalid_params".into());
                }
                let mut params = json!({"session_id":session,"operation":operation,"payload":body,
                    "request_id":client.request_id(),"expected_revision":snapshot["revision"]});
                if operation != "rename" {
                    let generation = &snapshot["execution_generation"];
                    if generation.is_null() {
                        return Err("invalid_params".into());
                    }
                    params["expected_generation"] = generation.clone();
                }
                params
            }
        };
        loop {
            let budget = self.timeouts.get(operation).copied();
            let reply = match client.rpc("session.mutate", &params, budget) {
                Ok(value) => value,
                Err(e) => {
                    if !matches!(
                        e.as_str(),
                        "invalid_params"
                            | "revision_conflict"
                            | "stale_generation"
                            | "session_busy"
                            | "unknown_execution"
                            | "permission_denied"
                            | "model_resolution_failed"
                            | "provider_reauth_required"
                            | "nothing_to_compress"
                            | "unsupported_compress_options"
                            | "compression_failed"
                    ) {
                        self.pending.insert(k, (params, None));
                    }
                    return Err(e);
                }
            };
            if reply["status"] != "confirmation_required" {
                self.pending.insert(k, (params, Some(reply.clone())));
                return Ok(reply);
            }
            if confirm.is_none() || params["payload"].get("confirm").is_some() {
                return Err(model_refusal_text(&reply, confirm.is_some()));
            }
            if !confirm.as_mut().ok_or("confirmation_required")?(&reply)? {
                return Ok(
                    json!({"status":"cancelled","session_id":session,"operation":operation}),
                );
            }
            if reply["confirm"].is_null() {
                return Err("missing_confirmation_token".into());
            }
            params["request_id"] = Value::String(client.request_id());
            params["payload"]["confirm"] = reply["confirm"].clone();
        }
    }
}

pub fn model_refusal_text(reply: &Value, confirmed: bool) -> String {
    let reason = if confirmed {
        "the session changed before the confirmation landed; run /model again."
    } else {
        "this target needs a confirmation; run /model in an interactive session to confirm it."
    };
    format!(
        "{}\n\nModel not switched: {reason}",
        reply["confirm_message"].as_str().unwrap_or_default()
    )
}

pub fn confirmation_title(reply: &Value) -> &str {
    reply["warnings"]
        .as_array()
        .filter(|v| v.len() == 1)
        .and_then(|v| v[0]["title"].as_str())
        .unwrap_or("Model Selection Warning")
}

pub fn compress_payload(arg: &str) -> Result<Value, String> {
    let req = parse_compress_args(arg);
    if req.aggressive {
        return Err(AGGRESSIVE_UNSUPPORTED.into());
    }
    let mut out = json!({});
    if let Some(focus) = req.focus_topic {
        out["focus"] = Value::String(focus);
    }
    if req.preview {
        out["preview"] = Value::Bool(true);
    }
    if req.partial {
        out["partial"] = Value::Bool(true);
        out["keep_last"] = json!(req.keep_last);
    }
    Ok(out)
}

pub fn slash_mutation(command: &str, arg: &str) -> Result<(String, Value), String> {
    let name = command.trim_start_matches('/');
    let body = match name {
        "branch" if arg.is_empty() => json!({}),
        "branch" => json!({"title":arg}),
        "compress" => compress_payload(arg)?,
        "model" => {
            let mut words = arg.split_whitespace();
            let mut model = Vec::new();
            let mut provider = None;
            while let Some(raw) = words.next() {
                let flag = raw
                    .strip_prefix("--")
                    .or_else(|| raw.strip_prefix(['‒', '–', '—', '―']));
                match flag {
                    Some("global" | "refresh" | "once") => {
                        return Err("unsupported_model_options".into())
                    }
                    Some("session") => {}
                    Some("provider" | "reasoning") => match words.next() {
                        Some(v) if flag == Some("provider") => provider = Some(v),
                        Some(_) => {}
                        None => model.push(raw),
                    },
                    _ => model.push(raw),
                }
            }
            if model.is_empty() {
                return Err("unsupported_model_options".into());
            }
            let mut target = json!({"model":model.join(" ")});
            if let Some(value) = provider {
                target["provider"] = json!(value);
            }
            target
        }
        _ => return Err("unsupported_command".into()),
    };
    Ok((name.into(), body))
}

crate::native::inputs::required! {
    Entry {
        params,
        result,
    }
    Refusal {
        confirm_message,
    }
    Snapshot {
        execution_generation,
        revision,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        result ["result"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Refusal {
        status,
        warnings || [],
    }
}

crate::native::inputs::assign! {
    Entry {
        set_params ["params"],
        set_result ["result"],
    }
    Payload {
        set_focus ["focus"],
        set_preview ["preview"] => true,
    }
}

crate::native::inputs::checks! {
    Refusal {
        status_is_not_confirmation_required ["status"] ne => "confirmation_required",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Mock(Vec<Value>);
    impl Client for Mock {
        fn authorize(&self, _: &str, _: &str) -> bool {
            true
        }
        fn request_id(&mut self) -> String {
            self.0.len().to_string()
        }
        fn rpc(&mut self, method: &str, params: &Value, _: Option<u64>) -> Result<Value, String> {
            self.0.push(params.clone());
            if method == "session.resume" {
                return Ok(json!({"revision":3,"execution_generation":7}));
            }
            match self.0.len() {
                2 => Ok(json!({"status":"confirmation_required","confirm":"ticket"})),
                3 => Err("disconnected".into()),
                _ => Ok(json!({"status":"ok"})),
            }
        }
    }

    #[test]
    fn confirmed_retry_uses_same_fence_and_id() {
        let mut store = PreparedMutations::default();
        let mut client = Mock::default();
        let body = json!({"model":"a"});
        assert!(store
            .apply(
                &mut client,
                "s",
                "model",
                Payload::Fixed(&body),
                Some(&mut |_| Ok(true))
            )
            .is_err());
        let result = store
            .apply(&mut client, "s", "model", Payload::Fixed(&body), None)
            .unwrap();
        assert_eq!(result["status"], "ok");
        assert_eq!(client.0[2], client.0[3]);
        assert_ne!(client.0[1]["request_id"], client.0[2]["request_id"]);
        assert_eq!(client.0[2]["expected_generation"], 7);
    }

    #[test]
    fn slash_controls() {
        assert!(slash_mutation("/model", "m —once").is_err());
        assert!(compress_payload("--aggressive").is_err());
        assert_eq!(
            slash_mutation("/model", "m --provider custom").unwrap().1["provider"],
            "custom"
        );
    }
}
