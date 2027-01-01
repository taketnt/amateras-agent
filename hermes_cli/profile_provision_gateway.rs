//! Profile creation on a verified local gateway. Unknown outcomes must never be replayed.
use super::gateway_runtime_attach::GatewayDiscovery;
use super::profile_provision::{ProfileCreateReceipt, ProfileCreateRequest};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const CREATE_RPC_TIMEOUT: u64 = 300;
const UNKNOWN: &str = "creation uncertain; check amateras profile list before retrying";

#[derive(Debug)]
pub enum RpcFailure {
    NotSent,
    LostReply,
    Refusal(i64, String),
}

impl RpcFailure {
    /// Decode only a matching JSON-RPC reply. A malformed reply can arrive
    /// after publication and must never authorize local fallback.
    pub fn decode_reply(frame: &Value, id: &Value) -> Result<Value, Self> {
        if frame["jsonrpc"] != "2.0"
            || !(id.is_string() || id.is_i64() || id.is_u64())
            || frame.get("id") != Some(id)
            || frame.get("method").is_some()
        {
            return Err(Self::LostReply);
        }
        match (frame.get("result"), frame.get("error")) {
            (Some(value), None) if value.is_object() => Ok(value.clone()),
            (None, Some(error)) => {
                let code = error["code"].as_i64().ok_or(Self::LostReply)?;
                let reason = match code {
                    4061 | 4062 => error["data"]["type"].as_str(),
                    4001 | 4064 => error["data"]["reason"]
                        .as_str()
                        .or_else(|| error["message"].as_str()),
                    -32601 | 4000 | 5035 => Some("unavailable"),
                    _ => None,
                }
                .ok_or(Self::LostReply)?;
                Err(Self::Refusal(code, reason.into()))
            }
            _ => Err(Self::LostReply),
        }
    }
}
pub trait LocalGateway {
    fn authorized(&self, instance: &str, request: &ProfileCreateRequest) -> bool;
    fn profile_exists(&self, path: &Path) -> bool;
    fn rpc(
        &mut self,
        instance: &str,
        method: &str,
        args: &Value,
        timeout: u64,
    ) -> Result<Value, RpcFailure>;
    fn alias(&mut self, name: &str) -> Result<(Option<PathBuf>, Option<String>), &'static str>;
}

fn fallback(error: RpcFailure) -> Result<Option<ProfileCreateReceipt>, &'static str> {
    match error {
        RpcFailure::NotSent | RpcFailure::Refusal(4000 | 5035 | -32601, _) => Ok(None),
        RpcFailure::Refusal(4001, reason) if reason == "runtime_draining" => Ok(None),
        RpcFailure::Refusal(4001, reason) if reason == "profile_mismatch" => {
            Err("profile mismatch")
        }
        RpcFailure::Refusal(4064, reason) if reason == "profile_unavailable" => {
            Err("profile unavailable")
        }
        RpcFailure::Refusal(4061 | 4062, reason) => match reason.as_str() {
            "FileExistsError" => Err("profile exists"),
            "FileNotFoundError" => Err("source unavailable"),
            "ValueError" => Err("invalid create request"),
            _ => Err(UNKNOWN),
        },
        RpcFailure::LostReply | RpcFailure::Refusal(_, _) => Err(UNKNOWN),
    }
}

/// None is safe local fallback. The host pins the local instance throughout the RPC.
pub fn create_through_gateway(
    host: &mut impl LocalGateway,
    discovery: &GatewayDiscovery,
    root: &Path,
    request: &ProfileCreateRequest,
) -> Result<Option<ProfileCreateReceipt>, &'static str> {
    request.validate()?;
    let Some(endpoint) = discovery.endpoint.as_ref() else {
        return Ok(None);
    };
    if !root.is_absolute()
        || !discovery.attachable()
        || endpoint.instance_id.is_empty()
        || !host.authorized(&endpoint.instance_id, request)
    {
        return Err("unverified local gateway");
    }
    if !request.model.is_empty()
        || !request.mcp_servers.is_empty()
        || !request.keep_skills.is_empty()
    {
        return Err("these options require local provisioning");
    }
    let local = root.join("profiles").join(&request.name);
    let existed = host.profile_exists(&local);
    let args = json!({"name":request.name,"description":request.description,"clone_from":request.clone_from,
        "clone_all":request.clone_all,"clone_config":request.clone_config,"clone_channels":request.clone_channels,
        "no_skills":request.no_skills,"no_alias":true,"sync_imports":request.sync_imports,
        "mirror_credentials":false,"share_auth":false,"report":true});
    let answer = match host.rpc(
        &endpoint.instance_id,
        "profiles.create",
        &args,
        CREATE_RPC_TIMEOUT,
    ) {
        Ok(v) => v,
        Err(e) => return fallback(e),
    };
    if answer.get("ok").is_some_and(|ok| ok != true)
        || answer["name"] != request.name
        || answer["path"].as_str().map(Path::new) != Some(local.as_path())
        || answer["mirrored"] != answer["receipt"]["mirrored"]
        || answer["soul_written"] == true
    {
        return Err(UNKNOWN);
    }
    let mut data = answer["receipt"].clone();
    if let Some(warnings) = data.get_mut("warnings").and_then(Value::as_array_mut) {
        for warning in warnings {
            if warning.is_string() {
                *warning = json!("gateway reported a provisioning warning");
            }
        }
    }
    let mut made = ProfileCreateReceipt::from_wire(&data).ok_or(UNKNOWN)?;
    if made.path() != local
        || data["launch_label"] != endpoint.profile_id
        || data["source_label"]
            != request
                .clone_from
                .as_ref()
                .unwrap_or(&endpoint.profile_id)
                .as_str()
        || data["skills_opted_out"] != request.no_skills
        || !data["alias_path"].is_null()
        || !data["alias_collision"].is_null()
        || data["mirrored"]
            .as_object()
            .is_none_or(|m| m.iter().any(|(k, v)| k != "model_inherited" && v != false))
    {
        return Err(UNKNOWN);
    }
    if request.alias && !existed && host.profile_exists(&local) {
        made.apply_alias(host.alias(&request.name));
    }
    Ok(Some(made))
}

crate::native::failure::named! {
    GatewayCreateError: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        receipt,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Described {
        instance_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_reply_and_rejections_do_not_repeat_create() {
        assert!(fallback(RpcFailure::LostReply).is_err());
        assert!(fallback(RpcFailure::Refusal(4001, "profile_mismatch".into())).is_err());
        assert!(fallback(RpcFailure::Refusal(5000, "failure".into())).is_err());
    }

    #[test]
    fn safe_fallback_only_before_execution() {
        assert!(fallback(RpcFailure::NotSent).unwrap().is_none());
        assert!(
            fallback(RpcFailure::Refusal(4001, "runtime_draining".into()))
                .unwrap()
                .is_none()
        );
        assert!(fallback(RpcFailure::Refusal(-32601, String::new()))
            .unwrap()
            .is_none());
    }
}
