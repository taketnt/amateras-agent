use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/mcp/servers", "list_mcp_servers")
        .router("mcp")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/mcp/servers", "add_mcp_server")
        .router("mcp")
        .body("MCPServerCreate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/mcp/servers", "replace_mcp_servers")
        .router("mcp")
        .body("MCPServersReplace", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "DELETE",
        "/api/mcp/servers/{name:path}",
        "remove_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/test",
        "test_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
        Param::new("refresh", Kind::Bool, false).fallback("false"),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/auth",
        "auth_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/servers/{name:path}/auth",
        "mcp_server_sign_in",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/mcp/servers/{name:path}/sign-out",
        "sign_out_mcp_server",
    )
    .router("mcp")
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/oauth/flows/{flow_id}",
        "mcp_oauth_flow_status",
    )
    .router("mcp")
    .params(&[
        Param::new("flow_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/mcp/oauth/flows/{flow_id}",
        "cancel_mcp_oauth_flow",
    )
    .router("mcp")
    .params(&[
        Param::new("flow_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "GET",
        "/api/mcp/oauth/callback/{server_name:path}",
        "mcp_oauth_callback",
    )
    .router("mcp")
    .params(&[
        Param::new("server_name", Kind::Str, true),
        Param::new("code", Kind::Str, false),
        Param::new("state", Kind::Str, false),
        Param::new("error", Kind::Str, false),
        Param::new("iss", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/mcp/servers/{name:path}/enabled",
        "set_mcp_server_enabled",
    )
    .router("mcp")
    .body("MCPEnabledToggle", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/mcp/servers/{name:path}/tools",
        "set_mcp_server_tools",
    )
    .router("mcp")
    .body("MCPServerToolsUpdate", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new("GET", "/api/mcp/catalog", "list_removed_catalog").router("mcp"),
    Route::new(
        "POST",
        "/api/mcp/catalog/install",
        "install_removed_catalog_entry",
    )
    .router("mcp"),
];

crate::hermes_cli::config::readers! {
    ServerConfig {
        url,
    }
    Cfg {
        url,
        headers,
        auth,
        oauth_redirect_uri ["oauth", "redirect_uri"],
    }
}

crate::native::inputs::required! {
    Result {
        ok,
        prompts,
        resources,
        tools,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        url,
    }
    Result {
        error => "",
        prompts,
        resources,
    }
    ServerConfig {
        url,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_prompts ["prompts"],
        set_resources ["resources"],
    }
    Snapshot {
        set_tools ["tools"],
    }
}

crate::native::inputs::checks! {
    Cfg {
        has_url ["url"] truthy,
    }
    Result {
        prompts_is_not_null ["prompts"] ne => null,
        resources_is_not_null ["resources"] ne => null,
    }
}
use super::_common::{section, settings_owner};
use crate::hermes_cli::{
    mcp_config::{mcp_command, normalize_mcp_tools_filter, ConfigHost},
    web_deps::{Host, Invocation},
    web_server_mcp::{
        checked_server, mcp_server_summary, normalize_mcp_server_create, ServerSnapshot,
    },
    web_server_sessions::Response as Reply,
};
use crate::tools::mcp::{models::canonical_digest, transport::valid_name};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Each request obtains a profile-bound handle. The host checks permissions
/// and performs the comparison and replacement in its persistence layer.
pub trait ServerHost: ConfigHost {
    fn snapshot(&self) -> Result<ServerSnapshot, u16>;
    /// The local reference must be approved for this exact destination.
    fn has_local_key(&self, _name: &str, _url: &str) -> bool {
        false
    }
}
pub trait ServerFactory {
    type Handle: ServerHost;
    fn open(&self) -> Result<Self::Handle, u16>;
}
pub struct Servers<'a, F> {
    pub profiles: BTreeMap<String, &'a F>,
    pub default_profile: &'a str,
    pub writable: bool,
}
fn commit(
    h: &mut impl ServerHost,
    before: &Value,
    next: Value,
    op: &str,
    names: &BTreeSet<String>,
) -> Reply {
    if h.managed("") || h.managed("mcp_servers") {
        return Err(409);
    }
    let digest = canonical_digest(&next);
    for name in names {
        if h.managed(&format!("mcp_servers.{name}")) {
            return Err(409);
        }
        if !h.authorized(op, name, &digest) {
            return Err(403);
        }
    }
    if next != *before && !h.atomic_replace(&canonical_digest(before), &next) {
        return Err(409);
    }
    Ok(json!({"ok":true}))
}

pub fn replace_servers(h: &mut impl ServerHost, snapshot: &ServerSnapshot, body: &Value) -> Reply {
    let (servers, sources) = snapshot.resolved(h)?;
    let incoming = body["servers"].as_object().ok_or(422u16)?;
    let mut next = snapshot.config.clone();
    if !h.authorized("replace_all", "", &canonical_digest(&snapshot.config)) {
        return Err(403);
    }
    let mut rows = json!({});
    let mut changed = BTreeSet::new();
    for (name, item) in incoming {
        if snapshot.config["mcp_servers"].get(name) == Some(item) {
            rows[name] = item.clone();
            continue;
        }
        if snapshot.owners.get(name).is_some() {
            return Err(400);
        }
        if snapshot.config["mcp_servers"][name]
            .get("headers")
            .is_some()
            && item.get("headers").is_some()
            && item["url"] != snapshot.config["mcp_servers"][name]["url"]
        {
            return Err(409);
        }
        rows[name] = checked_server(name, item, |key| {
            h.has_local_key(key, item["url"].as_str().unwrap_or_default().trim())
        })?;
        changed.insert(name.clone());
    }
    for name in snapshot.config["mcp_servers"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k)
    {
        if incoming.contains_key(name) {
            continue;
        }
        if snapshot.owners.get(name).is_some() {
            return Err(400);
        }
        changed.insert(name.clone());
    }
    for name in &changed {
        if sources[name].is_string() {
            return Err(400);
        }
        if let Some(item) = servers.get(name) {
            if !h.authorized("get", name, &canonical_digest(item)) {
                return Err(403);
            }
        }
    }
    next["mcp_servers"] = rows;
    commit(h, &snapshot.config, next, "replace", &changed)
}

fn command_status(error: String) -> u16 {
    match error.as_str() {
        "server not found" => 404,
        "administrator-managed MCP configuration"
        | "MCP configuration changed or could not be saved"
        | "cannot remove a plugin-owned server" => 409,
        s if s.contains("denied") => 403,
        "OAuth operation unsuccessful" => 502,
        _ => 400,
    }
}

pub fn serve(h: &mut impl ServerHost, op: &str, name: &str, body: &Value, refresh: bool) -> Reply {
    let mut snapshot = h.snapshot()?;
    if op == "list_mcp_servers" {
        return snapshot.list(h);
    }
    if op == "replace_mcp_servers" {
        return replace_servers(h, &snapshot, body);
    }
    let (servers, sources) = snapshot.resolved(h)?;
    if op == "add_mcp_server" {
        let (id, cfg) = normalize_mcp_server_create(body, |key| {
            h.has_local_key(key, body["url"].as_str().unwrap_or_default().trim())
        })
        .map_err(|_| 400u16)?;
        if servers.get(&id).is_some()
            || snapshot.owners.get(&id).is_some()
            || snapshot.config["mcp_servers"].get(&id).is_some()
        {
            return Err(409);
        }
        let mut next = snapshot.config.clone();
        section(&mut next, "mcp_servers")[&id] = cfg.clone();
        commit(h, &snapshot.config, next, "add", &[id.clone()].into())?;
        return Ok(mcp_server_summary(&id, &cfg, None, None));
    }
    if !valid_name(name) {
        return Err(400);
    }
    let item = servers.get(name).ok_or(404u16)?;
    let plugin = sources[name].is_string();
    let mut reply = json!({"ok":true});
    let mut args = json!({"name":name});
    let action = match op {
        "remove_mcp_server" => {
            if plugin {
                return Err(409);
            }
            "remove"
        }
        "set_mcp_server_enabled" => {
            let enabled = body["enabled"].as_bool().ok_or(422u16)?;
            reply["name"] = json!(name);
            reply["enabled"] = json!(enabled);
            if enabled {
                "enable"
            } else {
                "disable"
            }
        }
        "set_mcp_server_tools" => {
            let filter = normalize_mcp_tools_filter(body).map_err(|_| 400u16)?;
            reply["name"] = json!(name);
            reply["tools"] = json!(filter);
            args["tools"] = json!(filter);
            "configure"
        }
        "test_mcp_server" => {
            args["refresh"] = json!(refresh);
            "test"
        }
        "sign_out_mcp_server" => "logout",
        _ => return Err(403),
    };
    if !matches!(action, "test" | "logout")
        && h.managed(if plugin {
            "plugins.mcp_tools"
        } else {
            "mcp_servers"
        })
    {
        return Err(409);
    }
    if action == "test" && !h.authorized("get", name, &canonical_digest(item)) {
        return Err(403);
    }
    args["mcp_action"] = json!(action);
    let result = mcp_command(
        h,
        &mut snapshot.config,
        &snapshot.portable,
        &snapshot.owners,
        &args,
    );
    if action != "test" {
        result.map_err(command_status)?;
        return Ok(reply);
    }
    match result {
        Ok(v) if v["ok"] == true => Ok(
            json!({"ok":true,"tools":v["tools"],"prompts":v["prompts"],"resources":v["resources"]}),
        ),
        Ok(v) => Ok(json!({"ok":false,"tools":[],"error":v["error"]})),
        Err(e) if e.contains("denied") => Err(403),
        Err(e) => Ok(
            json!({"ok":false,"tools":[],"error":if matches!(e.as_str(),"config_invalid"|"auth_required"|"connect_failed"|"server_start_failed"){&e}else{"MCP connection failed"}}),
        ),
    }
}
impl<F: ServerFactory> Host for Servers<'_, F> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        settings_owner(call, self.default_profile).is_ok()
            && call.principal.is_some_and(|p| p.local_owner)
            && match (call.request.route.method, call.request.route.operation) {
                ("GET", "list_mcp_servers" | "list_removed_catalog")
                | ("POST", "test_mcp_server" | "install_removed_catalog_entry") => true,
                ("POST", "sign_out_mcp_server") => {
                    self.writable
                        && call.principal.is_some_and(|p| {
                            matches!(
                                p.source,
                                crate::hermes_cli::dashboard_auth::base::Source::Session
                            )
                        })
                }
                (
                    "PUT",
                    "set_mcp_server_enabled" | "set_mcp_server_tools" | "replace_mcp_servers",
                )
                | ("DELETE", "remove_mcp_server")
                | ("POST", "add_mcp_server") => self.writable,
                _ => false,
            }
    }
    fn invoke(&self, call: Invocation<'_>) -> Reply {
        if !self.authorize(&call) {
            return Err(403);
        }
        let op = call.request.route.operation;
        match op {
            "list_removed_catalog" => return Ok(json!({"entries":[],"diagnostics":[]})),
            "install_removed_catalog_entry" => return Err(410),
            _ => {}
        }
        let args = call.arguments()?;
        let owner = settings_owner(&call, self.default_profile)?;
        let mut host = self.profiles.get(owner).ok_or(404u16)?.open()?;
        serve(
            &mut host,
            op,
            args["name"].as_str().unwrap_or_default(),
            call.json.unwrap_or(&Value::Null),
            args["refresh"] == true,
        )
    }
}
