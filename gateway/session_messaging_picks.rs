//! Session-scoped chat overrides. The host owns authorization and the model-switch lock.
use super::session_mutation_model::{is_model_reset, refuse_persistent};
use crate::persistence::{
    authority::runtime::{
        chat_pick_key, parse_mutation, ChatPickParams, ChatPickPreparation,
        SessionRuntimeRepository, SessionRuntimeState,
    },
    core::errors::{AuthorityRefusal, PersistenceError},
};
use serde_json::{json, Value};

pub fn is_chat_pick(platform: Option<&str>, operation: &str) -> bool {
    matches!(operation, "model" | "reasoning")
        && platform.is_some_and(|p| !p.is_empty() && p != "local")
}
pub(crate) fn refuse(reason: &str) -> PersistenceError {
    AuthorityRefusal::new(reason).into()
}
pub(crate) fn pick_params(params: &Value) -> Result<ChatPickParams, PersistenceError> {
    let invalid = || refuse("invalid_params");
    let op = params["operation"].as_str().ok_or_else(invalid)?;
    parse_mutation(op, &params["payload"])?;
    Ok(ChatPickParams {
        request_id: params["request_id"].as_str().ok_or_else(invalid)?.into(),
        operation: op.into(),
        payload: params["payload"].as_object().cloned().ok_or_else(invalid)?,
        expected_revision: params["expected_revision"].as_i64().ok_or_else(invalid)?,
        expected_generation: params["expected_generation"].as_i64().ok_or_else(invalid)?,
    })
}
pub struct Chat<'a> {
    pub runtime: &'a dyn SessionRuntimeRepository,
    pub epoch: i64,
    pub principal: &'a str,
    pub session: &'a str,
    pub owner: &'a str,
    pub platform: &'a str,
}
impl Chat<'_> {
    pub(crate) fn begin(
        &self,
        params: &Value,
    ) -> Result<(ChatPickParams, String, String, ChatPickPreparation), PersistenceError> {
        if params["session_id"] != self.session || self.session.is_empty() {
            return Err(refuse("invalid_params"));
        }
        let p = pick_params(params)?;
        let (key, digest) = chat_pick_key(self.principal, self.owner, &p)?;
        let row = self
            .runtime
            .prepare_chat_pick(self.epoch, &key, &digest, self.owner, &p)?;
        Ok((p, key, digest, row))
    }
    pub(crate) fn commit(
        &self,
        p: &ChatPickParams,
        key: &str,
        digest: &str,
        result: &Value,
    ) -> Result<Value, PersistenceError> {
        Ok(Value::Object(self.runtime.commit_chat_pick(
            self.epoch,
            key,
            digest,
            self.owner,
            p,
            result.as_object().ok_or_else(|| refuse("invalid_params"))?,
        )?))
    }
}

pub fn messaging_route_info(profile: &Value, channel: &Value, overrides: &Value) -> Value {
    let block = &profile["model"];
    let nonempty = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
    let mut out = json!({"model":block.as_str().or_else(||block["default"].as_str()).unwrap_or(""),
        "provider":block["provider"],"base_url":null,"api_mode":null});
    for source in [channel, overrides] {
        for key in ["model", "provider"] {
            if nonempty(&source[key]) {
                out[key] = source[key].clone();
            }
        }
    }
    for key in ["base_url", "api_mode"] {
        if nonempty(&overrides[key]) {
            out[key] = overrides[key].clone();
        } else if out["provider"] == block["provider"] {
            out[key] = block[key].clone();
        }
    }
    if out["base_url"]
        .as_str()
        .is_some_and(|s| s.contains(['@', '?', '#']))
    {
        out["base_url"] = Value::Null;
    }
    out
}

/// Resolve and verify warnings before publishing a new local override. No credentials are accepted.
pub fn apply_chat_pick(
    chat: &Chat<'_>,
    params: &Value,
    resolve: impl FnOnce(&Value, &SessionRuntimeState, bool) -> Result<(Value, bool), PersistenceError>,
    publish: impl FnOnce(&Value),
) -> Result<Value, PersistenceError> {
    let op = params["operation"].as_str().unwrap_or_default();
    if !is_chat_pick(Some(chat.platform), op) {
        return Err(refuse("invalid_params"));
    }
    let (p, key, digest, prepared) = chat.begin(params)?;
    let state = match prepared {
        ChatPickPreparation::Replay(saved) => return Ok(Value::Object(saved)),
        ChatPickPreparation::State(s) => s,
    };
    let payload = &params["payload"];
    let reset = op == "model" && is_model_reset(payload).map_err(refuse)?;
    let (resolved, persistent) = resolve(payload, &state, reset)?;
    let mut result = json!({"session_id":chat.session,"operation":op,"revision":state.revision,
        "execution_generation":state.generation});
    let effort = if op == "reasoning" {
        payload.get("effort")
    } else {
        payload.get("reasoning")
    };
    if let Some(e) = effort {
        if let Some(name) = e.as_str() {
            refuse_persistent(name.trim(), persistent).map_err(refuse)?;
        }
        result["effort"] = e.clone();
    }
    if op == "model" {
        if resolved["status"] == "confirmation_required" {
            for k in [
                "status",
                "confirm_required",
                "confirm",
                "target_model",
                "target_provider",
                "confirm_message",
                "warnings",
            ] {
                result[k] = resolved[k].clone();
            }
            return Ok(result);
        }
        if resolved["model"].as_str().is_none_or(str::is_empty) {
            return Err(refuse("model_resolution_failed"));
        }
        result["model"] = resolved["model"].clone();
        if reset {
            result["note"] = resolved["note"].clone();
        } else {
            result["provider"] = resolved["provider"].clone();
        }
    }
    let saved = chat.commit(&p, &key, &digest, &result)?;
    publish(&saved);
    Ok(saved)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
}

crate::native::inputs::fields! {
    Params {
        expected_generation,
    }
    Payload {
        provider => "",
        reasoning,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        api_mode,
        base_url,
        provider,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        status,
    }
    Override {
        api_mode,
        base_url,
        model,
        provider,
    }
}

crate::native::inputs::required! {
    Params {
        expected_revision,
        operation,
        payload,
        request_id,
    }
    Payload {
        effort,
        model,
        reasoning,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        reasoning ["reasoning"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model,
    }
}

crate::native::inputs::assign! {
    Fields {
        set_effort ["effort"],
    }
}

crate::native::inputs::checks! {
    Fields {
        status_is_confirmation_required ["status"] eq => "confirmation_required",
    }
    Payload {
        reasoning_is_persistent ["reasoning"] eq => "persistent",
    }
}
