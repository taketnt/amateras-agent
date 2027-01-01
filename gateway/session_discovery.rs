//! Discovery operates within the caller's authorized profile and workspace.
use super::session_contract::{AuthorityRefusal, SessionActor, SessionRef, SessionResult};
use serde_json::{json, Value};
pub trait Discovery {
    fn profile_matches(&self, name: &str, home: &str) -> bool;
    fn authorize_workspace(
        &self,
        actor: &SessionActor,
        target: &SessionRef,
    ) -> SessionResult<Option<String>>;
    fn catalog(
        &self,
        home: &str,
        scope: Option<&str>,
        completion: Option<&str>,
    ) -> SessionResult<Value>;
    fn plugins(&self, home: &str) -> SessionResult<PluginInventory>;
}
#[derive(Default)]
pub struct PluginInventory {
    pub plugins: Vec<Value>,
    pub toolsets: Vec<Value>,
    pub portable_mcp_servers: Vec<String>,
}
fn authorize(actor: &SessionActor, profile: &str) -> SessionResult<()> {
    if actor.profile_id != profile || !actor.capabilities.contains("session:read") {
        return Err(AuthorityRefusal::new("permission_denied"));
    }
    Ok(())
}
pub fn discover_commands(
    host: &impl Discovery,
    actor: &SessionActor,
    profile: &str,
    params: &Value,
    completion: bool,
) -> SessionResult<Value> {
    authorize(actor, profile)?;
    let invalid = || AuthorityRefusal::new("invalid_params");
    for (k, v) in params.as_object().ok_or_else(invalid)? {
        if !v.is_string()
            || !(matches!(k.as_str(), "profile" | "session_id") || completion && k == "text")
        {
            return Err(invalid());
        }
    }
    let scope = if let Some(id) = params["session_id"].as_str().filter(|s| !s.is_empty()) {
        let target = SessionRef {
            profile_id: profile.into(),
            session_id: id.into(),
        };
        actor.require(&target, "session:read")?;
        host.authorize_workspace(actor, &target)?
    } else {
        None
    };
    if params["profile"]
        .as_str()
        .is_some_and(|name| !name.is_empty() && !host.profile_matches(name, profile))
    {
        return Err(AuthorityRefusal::new("profile_mismatch"));
    }
    host.catalog(
        profile,
        scope.as_deref(),
        completion.then(|| params["text"].as_str().unwrap_or_default()),
    )
}
pub fn list_plugins(
    host: &impl Discovery,
    actor: &SessionActor,
    profile: &str,
    params: &Value,
) -> SessionResult<Value> {
    authorize(actor, profile)?;
    if params.as_object().is_none_or(|o| !o.is_empty()) {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    let mut inv = host.plugins(profile)?;
    inv.portable_mcp_servers.sort();
    let plugins:Vec<_>=inv.plugins.iter().map(|p|{
let s=|k:&str|p[k].as_str().unwrap_or_default();
let n=|k:&str|p[k].as_u64().unwrap_or_default();
json!({"name":s("name"),"key":s("key"),"version":s("version"),"enabled":p["enabled"]==true,"tools":n("tools"),"hooks":n("hooks"),"commands":n("commands"),"error":s("error")})
}).collect();
    let toolsets:Vec<_>=inv.toolsets.iter().map(|t|{
let mut platforms:Vec<_>=t["default_platforms"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
platforms.sort_unstable();
json!({"key":t["key"],"label":t["label"],"description":t["description"].as_str().unwrap_or_default(),"default_platforms":platforms})
}).collect();
    Ok(
        json!({"plugins":plugins,"toolsets":toolsets,"portable_mcp_servers":inv.portable_mcp_servers}),
    )
}

crate::native::inputs::fields! {
    Params {
        profile,
        session_id,
        text => "",
    }
}

crate::native::inputs::required! {
    Params {
        profile,
        session_id,
    }
}

crate::native::inputs::checks! {
    Params {
        has_profile ["profile"] truthy,
        has_session_id ["session_id"] truthy,
    }
}
