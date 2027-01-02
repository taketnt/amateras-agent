//! Isolated creation. The host owns authorized local storage, never credentials.
use super::{profile_channels, profile_model_seed, web_server_mcp};
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};

/// An endpoint and catalog supplied for one authorized profile. Never use
/// the launch profile's credentials to validate an editor selection.
#[derive(Default, Clone)]
pub struct ModelCatalog {
    pub ids: Vec<String>,
    pub base_url: Option<String>,
}
/// Validate and stage the model section without copying credentials or
/// endpoint-specific options across providers.
pub fn profile_model_pin(
    current: &Value,
    provider: &str,
    model: &str,
    catalog: &ModelCatalog,
) -> Result<Value, String> {
    use super::model_assignment::{entry_points_elsewhere, validated_main_model_selection};
    if catalog.ids.is_empty()
        || (!current.is_null() && !current.is_string() && !current.is_object())
    {
        return Err("Missing model catalog or invalid pin".into());
    }
    let url = catalog
        .base_url
        .as_deref()
        .map(str::trim)
        .unwrap_or_default();
    let (provider, model) =
        validated_main_model_selection(provider, model, Some(url), &catalog.ids, true)?;
    if provider == "custom" && url.is_empty() {
        return Err("Missing custom endpoint".into());
    }
    let same = current["provider"] == provider && !entry_points_elsewhere(current, url);
    let mut next = if current.is_object() {
        current.clone()
    } else {
        json!({})
    };
    if !same {
        // Unknown fields may also be route-specific. Retain only the
        // cross-provider selection policy, never an old route's options.
        if let Some(fields) = next.as_object_mut() {
            fields.retain(|k, _| k == "switch_context_confirm_tokens");
        }
    }
    next["provider"] = json!(provider);
    next["default"] = json!(model);
    if !url.is_empty() {
        next["base_url"] = json!(url);
    }
    Ok(next)
}

type Locks = HashMap<String, Weak<Mutex<()>>>;
static LOCKS: LazyLock<Mutex<Locks>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn create_lock(name: &str) -> Result<Arc<Mutex<()>>, &'static str> {
    let mut locks = LOCKS.lock().map_err(|_| "creation unavailable")?;
    locks.retain(|_, v| v.strong_count() > 0);
    let entry = locks.entry(name.to_ascii_lowercase()).or_default();
    let lock = entry.upgrade().unwrap_or_default();
    *entry = Arc::downgrade(&lock);
    Ok(lock)
}

pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub struct ProfileCreateRequest {
    pub name: String,
    pub clone_from: Option<String>,
    pub clone_all: bool,
    pub clone_config: bool,
    pub clone_channels: bool,
    pub no_skills: bool,
    pub sync_imports: bool,
    pub description: Option<String>,
    pub alias: bool,
    pub model: String,
    pub provider: String,
    pub mcp_servers: Vec<Value>,
    pub keep_skills: Vec<String>,
}

impl ProfileCreateRequest {
    pub fn fresh(&self) -> bool {
        self.clone_from.is_none() && !self.clone_all && !self.clone_config
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_name(&self.name)
            || self.name.eq_ignore_ascii_case("default")
            || self
                .clone_from
                .as_deref()
                .is_some_and(|n| !valid_name(n) || n.eq_ignore_ascii_case(&self.name))
        {
            return Err("invalid profile name or source");
        }
        if self.clone_channels && self.fresh() {
            return Err("cloning channels requires a source");
        }
        if self.provider.is_empty() != self.model.is_empty()
            || (!self.provider.is_empty() && !ADOPTED_PROVIDERS.contains(&self.provider.as_str()))
        {
            return Err("unsupported provider or missing model");
        }
        if self
            .keep_skills
            .iter()
            .any(|s| s.split('/').any(|p| !valid_name(p)))
        {
            return Err("invalid skill selection");
        }
        Ok(())
    }
}

/// Additional fields used only by the editor. Keep the local CLI request
/// independent of the transport and never interpret a target name as a path.
pub struct CreateOptions {
    pub request: ProfileCreateRequest,
    pub soul: Option<String>,
    pub report: bool,
}

impl CreateOptions {
    /// The caller validates the v1 schema before decoding these fields.
    pub fn from_params(p: &Value) -> Result<Self, &'static str> {
        let text = |name: &str| p[name].as_str().unwrap_or_default().trim().to_owned();
        let flag = |name: &str| crate::utils::env::is_truthy_value(&p[name], false);
        if flag("share_auth") || flag("mirror_credentials") {
            return Err("credential transfer unavailable");
        }
        let name = text("name");
        let source = text("clone_from");
        let description = text("description");
        let model = text("model");
        let provider = text("provider").to_ascii_lowercase();
        let all = flag("clone_all");
        if model.chars().any(char::is_control)
            || description.contains('\0')
            || description.len() > 65536
            || super::profiles::validate_profile_name(&name.to_ascii_lowercase()).is_err()
        {
            return Err("invalid profile request");
        }
        let request = ProfileCreateRequest {
            name,
            clone_config: flag("clone_config") || (!source.is_empty() && !all),
            clone_from: (!source.is_empty()).then_some(source),
            clone_all: all,
            clone_channels: flag("clone_channels"),
            no_skills: flag("no_skills"),
            sync_imports: flag("sync_imports"),
            alias: !flag("no_alias"),
            description: (!description.is_empty()).then_some(description),
            model,
            provider,
            mcp_servers: Vec::new(),
            keep_skills: Vec::new(),
        };
        request.validate()?;
        let soul = p["soul"].as_str().filter(|s| !s.trim().is_empty());
        if soul.is_some_and(|s| s.contains('\0') || s.len() > 4 << 20) {
            return Err("invalid soul document");
        }
        Ok(Self {
            request,
            soul: soul.map(str::to_owned),
            report: flag("report"),
        })
    }
}

pub struct ProfileCreateReceipt(Value);

impl ProfileCreateReceipt {
    pub fn from_wire(value: &Value) -> Option<Self> {
        let mut picked = json!({});
        for key in ["path", "display_path", "launch_label", "source_label"] {
            let s = value.get(key)?.as_str()?;
            if s.contains('\0') || (key == "path" && s.is_empty()) {
                return None;
            }
            picked[key] = json!(s);
        }
        for key in [
            "alias_path",
            "alias_collision",
            "memory_provider",
            "skills_synced",
            "served_now",
        ] {
            let v = value.get(key)?;
            if !v.is_null()
                && !match key {
                    "skills_synced" => v.is_u64(),
                    "served_now" => v.is_boolean(),
                    _ => v.is_string(),
                }
            {
                return None;
            }
            picked[key] = v.clone();
        }
        picked["skills_opted_out"] = json!(value.get("skills_opted_out")?.as_bool()?);
        let flags = value.get("mirrored")?.as_object()?;
        if !flags.values().all(|v| v.is_boolean() || v == "shared") {
            return None;
        }
        picked["mirrored"] = value["mirrored"].clone();
        for key in [
            "warnings",
            "cloned_plugins",
            "channels_left_behind",
            "shared_channels",
        ] {
            let rows = value.get(key)?.as_array()?;
            if !rows.iter().all(Value::is_string) {
                return None;
            }
            picked[key] = value[key].clone();
        }
        Some(Self(picked))
    }

    pub fn to_wire(&self) -> Value {
        self.0.clone()
    }

    pub fn path(&self) -> &Path {
        Path::new(self.0["path"].as_str().expect("validated path"))
    }

    pub fn apply_alias(&mut self, result: Result<(Option<PathBuf>, Option<String>), &'static str>) {
        match result {
            Ok((path, collision)) => {
                self.0["alias_path"] = json!(path.map(|p| p.to_string_lossy().into_owned()));
                self.0["alias_collision"] = json!(collision);
            }
            Err(_) => self.0["warnings"]
                .as_array_mut()
                .expect("warnings")
                .push(json!("alias wrapper failed")),
        }
    }
}

/// Only local public data may be staged. Publish atomically without replacing another profile.
pub trait ProvisionHost {
    fn authorized(&self, request: &ProfileCreateRequest) -> bool;
    fn model_available(&self, provider: &str, model: &str) -> bool;
    fn publish_new(&mut self, path: &Path, plan: &Value) -> Result<(), &'static str>;
    fn alias(&mut self, name: &str) -> Result<(Option<PathBuf>, Option<String>), &'static str>;
}

pub struct Source<'a> {
    pub launch: &'a str,
    pub config: &'a Value,
    pub installed_skills: &'a [String],
    pub served: &'a [String],
    pub channel_ids: &'a [&'a str],
}

pub fn provision_profile(
    host: &mut impl ProvisionHost,
    root: &Path,
    request: &ProfileCreateRequest,
    source: &Source<'_>,
) -> Result<ProfileCreateReceipt, &'static str> {
    request.validate()?;
    if !root.is_absolute() || !valid_name(source.launch) || !host.authorized(request) {
        return Err("local creation not authorized");
    }
    let label = request.clone_from.as_deref().unwrap_or(source.launch);
    if request.clone_channels
        && profile_channels::clone_channels_refusal(label, source.served, source.channel_ids)
    {
        return Err("channel already served by another profile");
    }
    let lock = create_lock(&request.name)?;
    let _guard = lock.lock().map_err(|_| "profile lock unavailable")?;
    let path = root.join("profiles").join(&request.name);
    let seed = profile_model_seed::launch_model_seed(source.config, str::to_owned);
    let inherited = request.model.is_empty();
    let (provider, model) = if inherited {
        (
            seed["model"]["provider"].as_str().unwrap_or(""),
            seed["model"]["default"].as_str().unwrap_or(""),
        )
    } else {
        (request.provider.as_str(), request.model.as_str())
    };
    let mut config = json!({});
    if ADOPTED_PROVIDERS.contains(&provider)
        && !model.is_empty()
        && host.model_available(provider, model)
    {
        config["model"] = json!({"provider":provider,"default":model});
    } else if !inherited {
        return Err("model unavailable");
    }
    for item in &request.mcp_servers {
        if !item["env"].is_null()
            || !item["args"].is_null()
            || item["url"]
                .as_str()
                .is_some_and(|url| url.contains(['@', '?', '#']))
        {
            return Err("local MCP configuration required");
        }
        let (name, mut entry) = web_server_mcp::normalize_mcp_server_create(item, |_| false)
            .map_err(|_| "invalid MCP server")?;
        if !valid_name(&name) || config["mcp_servers"].get(name.as_str()).is_some() {
            return Err("duplicate or invalid MCP server name");
        }
        entry["enabled"] = json!(false);
        config["mcp_servers"][name.as_str()] = entry;
    }
    let disabled: Vec<_> = source
        .installed_skills
        .iter()
        .filter(|s| !request.keep_skills.is_empty() && !request.keep_skills.contains(s))
        .collect();
    if !disabled.is_empty() {
        config["skills"] = json!({"disabled":disabled});
    }
    let plan = json!({"config":config,"description":request.description,
        "source":if request.fresh() { None } else { Some(label) },
        "clone_all":request.clone_all,"clone_config":request.clone_config,
        "public_channel_settings_only":request.clone_channels,"sync_imports":request.sync_imports,
        "no_skills":request.no_skills,"share_auth":false,"mirror_credentials":false});
    let left: &[&str] = if !request.fresh() && !request.clone_channels {
        source.channel_ids
    } else {
        &[]
    };
    let mut made = ProfileCreateReceipt::from_wire(&json!({
        "path":path.to_string_lossy(),"display_path":format!("~/.amateras/profiles/{}",request.name),
        "launch_label":source.launch,"source_label":label,"skills_synced":null,
        "skills_opted_out":request.no_skills,"alias_path":null,"alias_collision":null,
        "mirrored":{"env":false,"auth":false,"model_inherited":inherited && config["model"].is_object(),"voice":false},
        "warnings":[],"cloned_plugins":[],"memory_provider":null,
        "channels_left_behind":left,
        "shared_channels":[],"served_now":if source.served.is_empty() {None} else {Some(source.served.contains(&request.name))}
    })).ok_or("invalid receipt")?;
    host.publish_new(&path, &plan)?;
    if request.alias {
        made.apply_alias(host.alias(&request.name));
    }
    Ok(made)
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        provider,
        default,
    }
}

crate::native::inputs::fields! {
    Payload {
        owed,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        message_parts,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    DstModel {
        default_field ["default"],
        provider,
    }
    Raw {
        model || {},
    }
}

crate::native::inputs::required! {
    Mirrored {
        env,
    }
    ModelCfg {
        default_field ["default"],
        provider,
    }
    Seed {
        model,
    }
    Stripped {
        pool,
        providers,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ModelCfg {
        default_field ["default"],
        provider,
    }
    Seeded {
        copied,
        skipped_opt_out,
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_mcp_servers remove ["mcp_servers"] => null,
        setdefault_mcp_servers insert ["mcp_servers"] => {},
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_model ["model"],
    }
    Mirrored {
        set_env ["env"],
    }
    Raw {
        set_model ["model"],
    }
}

crate::native::inputs::checks! {
    DstModel {
        has_default ["default"] truthy,
        has_provider ["provider"] truthy,
    }
    Seeded {
        has_skipped_opt_out ["skipped_opt_out"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_are_name_scoped() {
        let a = create_lock("Alpha").unwrap();
        assert!(Arc::ptr_eq(&a, &create_lock("alpha").unwrap()));
        assert!(!Arc::ptr_eq(&a, &create_lock("beta").unwrap()));
        assert!(!valid_name("../escape"));
        assert!(!valid_name(""));
    }

    #[test]
    fn incomplete_receipts_are_not_success() {
        assert!(ProfileCreateReceipt::from_wire(&json!({"path":"profile"})).is_none());
    }
}
