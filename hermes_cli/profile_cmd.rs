//! Profile command dispatch for explicitly authorized local operations.
use super::{
    gateway_runtime_attach::GatewayDiscovery,
    profile_describer::{describe_profile, needs_description},
    profile_provision::{
        provision_profile, valid_name, ProfileCreateRequest, ProvisionHost, Source,
    },
    profile_provision_gateway::{create_through_gateway, LocalGateway},
};
use serde_json::{json, Value};
use std::path::Path;

pub const PROFILE_ACTIONS: &[&str] = &[
    "status",
    "list",
    "use",
    "create",
    "delete",
    "describe",
    "show",
    "alias",
    "rename",
    "purge-identity",
    "migrate-identity",
    "export",
    "import",
    "install",
    "update",
    "info",
];

fn flag(args: &Value, key: &str) -> bool {
    args[key].as_bool().unwrap_or(false)
}

pub fn create_request(args: &Value) -> Result<ProfileCreateRequest, &'static str> {
    let clone_from = match &args["clone_from"] {
        Value::Null => None,
        Value::String(s) => Some(s.trim().to_owned()),
        _ => return Err("invalid clone source"),
    };
    let req = ProfileCreateRequest {
        name: args["profile_name"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_owned(),
        clone_config: flag(args, "clone") || clone_from.is_some(),
        clone_from,
        clone_all: flag(args, "clone_all"),
        clone_channels: flag(args, "clone_channels"),
        no_skills: flag(args, "no_skills"),
        sync_imports: flag(args, "sync_imports"),
        description: args["description"].as_str().map(str::to_owned),
        alias: !flag(args, "no_alias"),
        model: String::new(),
        provider: String::new(),
        mcp_servers: Vec::new(),
        keep_skills: Vec::new(),
    };
    req.validate()?;
    if !req.fresh() && flag(args, "no_credentials") {
        return Err("--no-credentials cannot be combined with cloning");
    }
    Ok(req)
}

pub trait ProfileCommands: ProvisionHost + LocalGateway {
    fn allow_command(&self, action: &str, args: &Value) -> bool;
    /// Public profile metadata only, never credentials or raw configuration.
    fn profiles(&self) -> Vec<Value>;
    fn save_description(&mut self, name: &str, text: &str, auto: bool) -> Result<(), &'static str>;
    /// Previously approved response, no inference performed by this command.
    fn supplied_description(&self, name: &str) -> Option<String>;
    /// Host enforces filesystem boundaries and confirms destructive changes.
    fn local_action(&mut self, action: &str, args: &Value) -> Result<Value, &'static str>;
}

fn describe(
    host: &mut impl ProfileCommands,
    args: &Value,
    name: &str,
) -> Result<Value, &'static str> {
    let all = flag(args, "all_missing");
    let auto = flag(args, "auto");
    let overwrite = flag(args, "overwrite");
    let text = args["text"].as_str().filter(|s| !s.is_empty());
    if all && (!auto || !name.is_empty()) || auto && text.is_some() || !all && !valid_name(name) {
        return Err("use a profile name with --text or --auto, or --all with --auto");
    }
    let mut outcomes = Vec::new();
    for mut row in host.profiles() {
        let Some(id) = row["name"]
            .as_str()
            .filter(|id| valid_name(id))
            .map(str::to_owned)
        else {
            continue;
        };
        if !all && name != id || all && !overwrite && !needs_description(&row) {
            continue;
        }
        if !auto && text.is_none() {
            return Ok(
                json!({"name":id,"description":row["description"],"description_auto":row["description_auto"]}),
            );
        }
        let result = if let Some(value) = text {
            host.save_description(&id, value, false)
        } else {
            host.supplied_description(&id)
                .ok_or("no authorized response supplied")
                .and_then(|raw| describe_profile(&mut row, &raw, overwrite))
                .and_then(|description| host.save_description(&id, &description, true))
        };
        if !all {
            result?;
        }
        outcomes.push(json!({"profile_name":id,"ok":result.is_ok()}));
    }
    if outcomes.is_empty() && !all {
        return Err("profile not found");
    }
    Ok(Value::Array(outcomes))
}

pub fn cmd_profile(
    host: &mut impl ProfileCommands,
    root: &Path,
    discovery: &GatewayDiscovery,
    source: &Source<'_>,
    args: &Value,
) -> Result<Value, &'static str> {
    let action = args["profile_action"].as_str().unwrap_or("status");
    if !args.is_object() || !PROFILE_ACTIONS.contains(&action) || !host.allow_command(action, args)
    {
        return Err("unknown or unauthorized profile action");
    }
    let name = args["profile_name"].as_str().unwrap_or("");
    match action {
        "create" => {
            let request = create_request(args)?;
            let receipt = match create_through_gateway(host, discovery, root, &request)? {
                Some(receipt) => receipt,
                None => provision_profile(host, root, &request, source)?,
            };
            Ok(receipt.to_wire())
        }
        "describe" => describe(host, args, name),
        "status" | "show" | "list" => {
            let target = if action == "status" {
                source.launch
            } else {
                name
            };
            let rows: Vec<_> = host.profiles().into_iter().filter_map(|row| {
                let id = row["name"].as_str()?;
                let active = id == source.launch || (source.launch == "default" && row["is_default"] == true);
                if action == "status" && !active || action == "show" && id != target {
                    return None;
                }
                Some(json!({"name":id,"active":active,"display_name":row["display_name"],
                    "model":row["model"],"provider":row["provider"],"gateway_running":row["gateway_running"],
                    "skill_count":row["skill_count"],"alias_name":row["alias_name"],
                    "distribution_name":row["distribution_name"],"distribution_version":row["distribution_version"],
                    "description":row["description"]}))
            }).collect();
            if action == "list" {
                Ok(Value::Array(rows))
            } else {
                rows.into_iter().next().ok_or("profile not found")
            }
        }
        "rename" | "migrate-identity" => {
            let old = args["old_name"].as_str().unwrap_or("");
            let new = args["new_name"].as_str().unwrap_or("");
            if !valid_name(old) || !valid_name(new) || old.eq_ignore_ascii_case(new) {
                return Err("invalid rename");
            }
            host.local_action(action, args)
        }
        "import" | "install" => host.local_action(action, args),
        _ => {
            if !valid_name(name) {
                return Err("invalid profile name");
            }
            if matches!(action, "delete" | "purge-identity")
                && (name.eq_ignore_ascii_case("default")
                    || name.eq_ignore_ascii_case(source.launch)
                    || !flag(args, "yes"))
            {
                return Err("cannot remove active, default, or unconfirmed profile");
            }
            host.local_action(action, args)
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        env_requires || [],
        name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Meta {
        description || "",
        description_auto,
    }
}

crate::native::inputs::required! {
    Er {
        default_field ["default"],
        description,
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Er {
        default_field ["default"],
        description,
        required => true,
    }
    Mirrored {
        env,
        model_inherited,
    }
}

crate::native::inputs::checks! {
    Er {
        default_is_not_null ["default"] ne => null,
        has_description ["description"] truthy,
    }
    Mirrored {
        has_env ["env"] truthy,
        has_model_inherited ["model_inherited"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_clone_options() {
        for args in [
            json!({"profile_name":"work","clone_from":" "}),
            json!({"profile_name":"work","clone_all":true,"no_credentials":true}),
            json!({"profile_name":"work","clone_channels":true}),
            json!({"profile_name":"work","clone_from":"WORK"}),
        ] {
            assert!(create_request(&args).is_err());
        }
    }

    #[test]
    fn clone_source_implies_config_clone() {
        let request =
            create_request(&json!({"profile_name":"work","clone_from":"base","no_alias":true}))
                .unwrap();
        assert!(request.clone_config && !request.alias && !request.fresh());
    }
}
