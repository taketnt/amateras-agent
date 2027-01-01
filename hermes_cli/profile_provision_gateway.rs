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
        RpcFailure::Refusal(_, reason) => match reason.as_str() {
            "FileExistsError" => Err("profile exists"),
            "FileNotFoundError" => Err("source unavailable"),
            "ValueError" => Err("invalid create request"),
            _ => Err(UNKNOWN),
        },
        RpcFailure::LostReply => Err(UNKNOWN),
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
