//! Local session lifecycle. The caller supplies a resolved policy and authenticated actor.
use crate::persistence::{
    authority::{bindings::*, vocabulary::OwnerRule},
    core::{errors::AuthorityRefusal, fences::AuthorityEpoch, identity::SessionId},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, PartialEq, Eq)]
pub struct Actor {
    pub profile: String,
    pub subject: String,
    pub transport: String,
    pub capabilities: HashSet<String>,
}

impl Actor {
    pub fn allows(&self, capability: &str) -> bool {
        !self.subject.trim().is_empty()
            && !self.profile.trim().is_empty()
            && !self.transport.is_empty()
            && self.capabilities.contains(capability)
    }
}

#[derive(Default)]
pub struct LocalSessionAdapter {
    sources: HashMap<String, Arc<Value>>,
}

impl LocalSessionAdapter {
    pub fn register_source(
        &mut self,
        source: Arc<Value>,
        detached_route: Option<&str>,
    ) -> Result<(), &'static str> {
        let key = detached_route
            .or_else(|| source["chat_id"].as_str())
            .filter(|k| !k.is_empty())
            .ok_or("invalid_params")?;
        if detached_route.is_none() && source["platform"] != "local" {
            return Err("permission_denied");
        }
        self.sources.insert(key.to_owned(), source);
        Ok(())
    }
    pub fn kept_source(&self, key: &str, source: Arc<Value>) -> Arc<Value> {
        self.sources
            .get(key)
            .filter(|v| v.as_ref() == source.as_ref())
            .cloned()
            .unwrap_or(source)
    }
    pub fn authorize_source(&self, key: &str, source: &Arc<Value>, live: &[Arc<Value>]) -> bool {
        self.sources
            .get(key)
            .is_some_and(|s| Arc::ptr_eq(s, source))
            && live.iter().any(|s| Arc::ptr_eq(s, source))
    }
    pub fn forget(&mut self, key: &str, source: &Arc<Value>) {
        if self
            .sources
            .get(key)
            .is_some_and(|s| Arc::ptr_eq(s, source))
        {
            self.sources.remove(key);
        }
    }
    pub fn disconnect(&mut self) {
        self.sources.clear();
    }
    pub fn get_chat_info(&self, chat_id: &str) -> Value {
        json!({"id":chat_id,"type":"dm"})
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn stage_binding(
    actor: &Actor,
    profile: &str,
    request: &str,
    sid: SessionId,
    route: &str,
    now: &str,
    policy: Object,
    legacy: bool,
) -> Result<NewSessionBinding, String> {
    if actor.profile != profile {
        return Err("profile_mismatch".into());
    }
    if !actor.allows("session:create") {
        return Err("permission_denied".into());
    }
    if [
        "api_key",
        "access_token",
        "authorization",
        "password",
        "private_secrets",
    ]
    .iter()
    .any(|k| policy.get(*k).is_some_and(|v| !v.is_null()))
    {
        return Err("invalid_params".into());
    }
    let origin = json!({"platform":"local","chat_id":sid.0,"user_id":actor.subject,"profile":profile,"chat_type":"dm"});
    let entry = json!({"session_key":route,"session_id":sid.0,"created_at":now,"updated_at":now,
        "origin":origin,"platform":"local"});
    let created_source = policy
        .get("source")
        .and_then(Value::as_str)
        .map(str::to_owned);
    NewSessionBinding::new(SessionBindingInput {
        profile_id: profile.into(),
        principal_id: actor.subject.clone(),
        request_id: request.into(),
        route: route.into(),
        entry: entry.as_object().cloned().ok_or("invalid_params")?,
        legacy_session_id: legacy.then(|| sid.0.clone()),
        lineage: legacy.then(|| vec![sid.clone()]),
        session_id: sid,
        policy,
        created_source,
    })
}

pub fn stage_local_session(
    actor: &Actor,
    profile: &str,
    request: &str,
    now: &str,
    policy: Object,
    route_for: impl FnOnce(&SessionId) -> String,
) -> Result<NewSessionBinding, String> {
    let id = local_session_id(profile, &actor.subject, request);
    let route = route_for(&id);
    stage_binding(actor, profile, request, id, &route, now, policy, false)
}

pub fn commit_local_session(
    store: &dyn SessionBindingRepository,
    epoch: AuthorityEpoch,
    binding: &NewSessionBinding,
    owner: Option<&OwnerRule>,
    client: Option<&Object>,
) -> BindingResult<ReservedBinding> {
    if binding.legacy_session_id.is_some() && owner.is_none() {
        return Err(AuthorityRefusal::new("permission_denied").into());
    }
    store.reserve(epoch, binding, client, owner)
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        enabled,
        effort,
    }
}

crate::native::inputs::fields! {
    Params {
        model,
        project_id,
    }
    Request {
        follow_profile_config,
        source => "cli",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        provider,
    }
    Row {
        archived,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        effort || "",
        model || {},
    }
    Defaults {
        model,
    }
    Route {
        api_mode,
        base_url,
    }
}

crate::native::inputs::required! {
    Info {
        launch_request,
        lazy,
        model,
    }
    Params {
        project_id,
    }
    Receipt {
        entry,
        lineage,
        policy,
        principal_id,
        profile_id,
        request_id,
        route,
        session_id,
    }
    Staged {
        session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Receipt {
        lineage ["lineage"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        enabled,
    }
    Effective {
        agent || {},
        model || {},
    }
    Receipt {
        legacy_session_id,
    }
}

crate::native::inputs::edits! {
    Info {
        pop_provider remove ["provider"] => null,
    }
}

crate::native::inputs::assign! {
    Defaults {
        set_model ["model"] => {},
    }
    Info {
        set_approval_mode ["approval_mode"],
        set_client ["client"],
        set_config_warning ["config_warning"],
        set_launch_request ["launch_request"],
        set_provider ["provider"] => "nous",
    }
}

crate::native::inputs::checks! {
    Info {
        has_provider ["provider"] truthy,
    }
    Params {
        has_model ["model"] truthy,
        has_project_id ["project_id"] truthy,
    }
    Request {
        follow_profile_config_is_true ["follow_profile_config"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Route {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}
