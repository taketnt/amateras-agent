//! Native transport binding and guarded legacy adoption.
use super::session_local::{commit_local_session, stage_binding, Actor};
use crate::{
    persistence::{
        authority::{
            bindings::{BindingResult, Object, ReservedBinding, SessionBindingRepository},
            vocabulary::OwnerRule,
        },
        core::{errors::AuthorityRefusal, fences::AuthorityEpoch, identity::SessionId},
        sqlite::conversation::_store::sessions::{get_session, parse_model_config},
    },
    session_rules::legacy_local as legacy,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

#[derive(Default)]
pub struct NativeTransports(HashMap<String, Actor>);
impl NativeTransports {
    pub fn bind_native_transport(
        &mut self,
        actor: &Actor,
        identity: &Value,
        profile: &str,
        instance: &str,
        host_owner: &str,
    ) -> bool {
        self.0.remove(&actor.transport);
        let native = identity["provider"] == "local"
            && identity["profile_id"] == profile
            && !instance.is_empty()
            && identity["instance_id"] == instance;
        if (native || actor.subject == host_owner)
            && actor.profile == profile
            && actor.allows("session:create")
        {
            self.0.insert(actor.transport.clone(), actor.clone());
            return true;
        }
        false
    }
    pub fn unbind_native_transport(&mut self, actor: &Actor) {
        if self.0.get(&actor.transport) == Some(actor) {
            self.0.remove(&actor.transport);
        }
    }
    pub fn native_reader(&self, actor: &Actor) -> bool {
        self.0.get(&actor.transport) == Some(actor)
            && actor.allows("session:create")
            && actor.allows("session:read")
    }
}
pub(crate) fn rule(owner: &OwnerRule) -> legacy::OwnerRule {
    legacy::OwnerRule {
        host_subject: owner.host_subject.clone(),
        messaging_labels: owner.messaging_labels.clone(),
        login_providers: owner.login_providers.clone(),
    }
}
pub fn legacy_row(row: &Value) -> Value {
    let mut out = json!({});
    for k in [
        "source",
        "user_id",
        "session_key",
        "chat_id",
        "profile_name",
        "origin_json",
    ] {
        out[k] = row[k].clone();
    }
    if out["origin_json"].is_null() && !row["origin"].is_null() {
        out["origin_json"] = json!(row["origin"].to_string());
    }
    out
}
pub fn bot_chat_row(row: &Value) -> bool {
    parse_model_config(&row["model_config"])["follow_profile_config"] == true
        || row["title"]
            .as_str()
            .is_some_and(|v| v.trim() == "Bot Chat")
}
pub fn managed_workers_on(config: &Value) -> bool {
    config["gateway"]["managed_workers"] == true
}
pub fn legacy_launch_params(row: &Value) -> (Value, Option<String>) {
    let mut out = json!({});
    let cfg = parse_model_config(&row["model_config"]);
    if let Some(model) = row["model"].as_str().filter(|s| !s.is_empty()) {
        out["model"] = json!(model);
    }
    for cwd in [
        row["cwd"].as_str(),
        (row["source"] == "acp")
            .then(|| cfg["cwd"].as_str())
            .flatten(),
    ]
    .into_iter()
    .flatten()
    {
        let path = Path::new(cwd);
        if path.is_absolute() && path.is_dir() {
            out["cwd"] = json!(cwd);
            break;
        }
    }
    let provider = cfg["provider"].as_str().unwrap_or("").trim();
    if let Some(url) = cfg["base_url"].as_str().map(str::trim).filter(|s| {
        (s.starts_with("https://") || s.starts_with("http://"))
            && !s.contains(['@', '?', '#'])
            && !s.contains(char::is_whitespace)
    }) {
        out["base_url"] = json!(url);
    }
    let mut mode = cfg["api_mode"].as_str().map(str::to_owned);
    if provider.eq_ignore_ascii_case("custom") && out["base_url"].is_null() {
        mode = None;
    } else if !provider.is_empty() {
        out["provider"] = json!(provider);
    }
    let reason = &cfg["reasoning_config"];
    let effort = if reason["enabled"] == false {
        Some("none")
    } else {
        reason.as_str().or_else(|| reason["effort"].as_str())
    };
    if let Some(v @ ("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max")) = effort {
        out["reasoning"] = json!(v);
    }
    if let Some(v @ ("auto" | "default" | "flex" | "priority" | "fast" | "standard")) =
        cfg["service_tier"].as_str()
    {
        out["service_tier"] = json!(v);
    }
    (out, mode)
}
pub fn legacy_bot_chat_launch(
    row: &Value,
    mut params: Value,
    mut api_mode: Option<String>,
    composer_pick_holds: bool,
) -> (Value, Option<String>) {
    if bot_chat_row(row) {
        if params["model"].is_null() || !composer_pick_holds {
            if let Some(obj) = params.as_object_mut() {
                obj.retain(|k, _| matches!(k.as_str(), "cwd" | "source"));
            }
            api_mode = None;
        }
        if params.is_object() {
            params["follow_profile_config"] = json!(true);
        }
    }
    (params, api_mode)
}

#[allow(clippy::too_many_arguments)]
pub fn adopt_legacy_session<G>(
    db: &Connection,
    store: &dyn SessionBindingRepository,
    epoch: AuthorityEpoch,
    actor: &Actor,
    transports: &NativeTransports,
    profile: &str,
    sid: &str,
    owner: &OwnerRule,
    now: &str,
    route: &str,
    acquire_writer: impl FnOnce(&str) -> BindingResult<G>,
    resolve_policy: impl FnOnce(&Value, Option<String>) -> BindingResult<Object>,
) -> BindingResult<ReservedBinding> {
    if actor.profile != profile {
        return Err(AuthorityRefusal::new("profile_mismatch").into());
    }
    if !transports.native_reader(actor) {
        return Err(AuthorityRefusal::new("not_found").into());
    }
    let _guard = acquire_writer(sid)?;
    let row = get_session(db, sid)
        .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?
        .ok_or_else(|| AuthorityRefusal::new("not_found"))?;
    let rules = rule(owner);
    let saved = legacy_row(&row);
    legacy::validate_legacy_row(profile, &saved, Some(&actor.subject), Some(&rules))
        .map_err(AuthorityRefusal::new)?;
    let (mut params, mode) = legacy_launch_params(&row);
    params["source"] = json!(legacy::legacy_creation_source(&saved, Some(&rules)));
    let policy = resolve_policy(&params, mode)?;
    let binding = stage_binding(
        actor,
        profile,
        &format!("legacy:{sid}"),
        SessionId::from(sid),
        route,
        now,
        policy,
        true,
    )
    .map_err(|_| AuthorityRefusal::new("invalid_params"))?;
    commit_local_session(store, epoch, &binding, Some(owner), None)
}

crate::hermes_cli::config::readers! {
    Config {
        gateway,
        model,
        providers,
        custom_providers,
    }
    ModelCfg {
        default,
        provider,
    }
}

pub fn matches_terminal_surfaces(value: &str) -> bool {
    matches!(value, "cli" | "tui")
}

crate::native::inputs::fields! {
    Params {
        base_url,
        model,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Model {
        selection_profile,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        default_field ["default"] || "",
    }
    Route {
        api_mode,
        base_url => "",
    }
    Runtime {
        provider,
    }
}

crate::native::inputs::required! {
    Params {
        model,
        source,
    }
    Saved {
        base_url,
        provider,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        base_url ["base_url"],
        cwd ["cwd"],
        model ["model"],
        provider ["provider"],
    }
    Picked {
        model ["model"],
        reasoning ["reasoning"],
    }
    Route {
        base_url ["base_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Composer {
        model || "",
        provider || "",
    }
    Config {
        custom_providers,
        gateway,
        model,
    }
    Gateway {
        managed_workers,
    }
    Identity {
        instance_id,
        profile_id,
        provider,
    }
    ModelCfg {
        provider,
    }
    Pins {
        reasoning,
    }
    Reasoning {
        effort,
        enabled,
    }
    Saved {
        cwd,
        gateway_runtime,
        reasoning_config,
        service_tier,
    }
}

crate::native::inputs::edits! {
    Config {
        setdefault_model insert ["model"] => {},
    }
    Params {
        pop_base_url remove ["base_url"] => null,
        pop_provider remove ["provider"] => null,
    }
    Route {
        pop_api_mode remove ["api_mode"] => null,
        pop_base_url remove ["base_url"],
        pop_provider remove ["provider"],
        setdefault_provider insert ["provider"] => "custom",
    }
}

crate::native::inputs::assign! {
    Config {
        set_model ["model"],
    }
    Params {
        set_cwd ["cwd"],
        set_provider ["provider"],
        set_reasoning ["reasoning"],
        set_service_tier ["service_tier"],
        set_source ["source"],
    }
    Route {
        set_base_url ["base_url"],
    }
}

crate::native::inputs::checks! {
    Gateway {
        managed_workers_is_true ["managed_workers"] eq => true,
    }
    Identity {
        provider_is_local ["provider"] eq => "local",
    }
    Model {
        selection_profile_is_null ["selection_profile"] eq => null,
    }
}

crate::native::inputs::normalized! {
    Composer {
        model_strip ["model"] trim true true => "",
        provider_strip ["provider"] trim true true => "",
    }
    ModelCfg {
        default_field_strip ["default"] trim true true => "",
    }
    Route {
        provider_lower ["provider"] lower false false => "",
    }
}

/// The owner resolves title/lineage and the active composer override from its
/// own history. No client-supplied title or request can designate a Bot Chat.
#[derive(Clone, Copy, Default)]
pub struct BotChat {
    pub follows: bool,
    pub canonical: bool,
    pub composer_pick: bool,
}
pub fn adopt_bot_policy(
    old: &Value,
    live: &Value,
    picked: &std::collections::HashSet<String>,
    chat: BotChat,
) -> super::session_policy::PolicyResult<Value> {
    use super::session_policy::{decode, ensure_section, follows_profile, profile_target};
    use crate::tools::toolsets::{strings, CLIENT_SURFACE_TOOLSETS};
    if old["ignore_user_config"] == true {
        return Ok(old.clone());
    }
    let mut policy = old.clone();
    let request = decode(old, "request_json")?;
    let mut config = decode(old, "config_json")?;
    if chat.follows && !follows_profile(old) && request.get("follow_profile_config").is_none() {
        if chat.composer_pick
            || (picked.contains("model") && config["model"]["selection_profile"].is_null())
        {
            ensure_section(&mut config, "model")?["selection_profile"] =
                json!(profile_target(live));
        }
        if picked.contains("reasoning") && !config["session_pins"]["reasoning"].is_boolean() {
            ensure_section(&mut config, "session_pins")?["reasoning"] = json!(true)
        }
        config["follow_adopted"] = json!(true);
        policy["config_json"] = json!(config.to_string());
    }
    if chat.canonical
        && matches_terminal_surfaces(old["source"].as_str().unwrap_or_default())
        && !managed_workers_on(&config)
    {
        policy["source"] = json!("gui");
        policy["platform"] = json!("desktop");
        if request.get("toolsets").is_none() && old["editor_mcp_json"].is_null() {
            let mut tools = strings(&old["toolsets"]);
            let disabled = strings(&config["agent"]["disabled_toolsets"]);
            for group in CLIENT_SURFACE_TOOLSETS {
                if group == "desktop_ui" || !disabled.contains(group) {
                    tools.insert(group.into());
                }
            }
            policy["toolsets"] = json!(tools);
        }
    }
    Ok(policy)
}
