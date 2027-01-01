//! An authenticated request adapter, not a standalone dashboard server.
use super::{
    dashboard_auth::{
        base::Principal, body_limit, middleware, native_http, prefix::normalise_prefix,
        request_utils::Origin,
    },
    web_deps::{Host, Invocation},
    web_models,
    web_routers::status_public,
    web_server::{self, Matched},
    web_server_boundary,
    web_server_surface::AppState,
};
use serde_json::{json, Value};
use std::io::Read;
pub struct Request<'a> {
    pub method: &'a str,
    pub target: &'a str,
    pub host: &'a str,
    pub origin: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub length: Option<&'a str>,
    /// Only the transport's verifier can supply this identity. No forwarded header fallback.
    pub principal: Option<&'a Principal>,
}
pub struct App {
    origin: Origin,
    prefix: String,
    maximum: usize,
    surface: String,
    commit: Option<String>,
}
impl App {
    pub fn new(origin: &str, prefix: &str, maximum: usize, surface: &str) -> Result<Self, u16> {
        if !matches!(surface, "gateway" | "webapp") || maximum == 0 {
            return Err(400);
        }
        Ok(Self {
            origin: Origin::parse(origin).ok_or(400u16)?,
            prefix: normalise_prefix(prefix)?,
            maximum,
            surface: surface.into(),
            commit: option_env!("AMATERAS_BUILD_COMMIT").map(str::to_owned),
        })
    }
    pub fn dispatch(
        &self,
        req: Request<'_>,
        body: impl Read,
        host: &dyn Host,
    ) -> Result<Value, u16> {
        web_server_boundary::check_origin(&self.origin, req.host, req.origin)?;
        let mut matched = web_server::resolve(req.method, req.target, &self.prefix)?;
        let route = matched.route;
        if !self.state().visible(route) {
            return Err(404);
        }
        middleware::admit(route, req.principal, req.origin)?;
        matched.validate_params()?;
        if route.operation == "peer_forward" {
            let (profile, _) = super::web_routers::peer::target(req.method, &matched.path["path"])
                .ok_or(404u16)?;
            if profile.is_some() && req.principal.and_then(|p| p.profile.as_deref()) != profile {
                return Err(403);
            }
        }
        if route.operation == "room_link_forward"
            && !super::web_routers::room_link::allowed(req.method, &matched.path["path"])
        {
            return Err(404);
        }
        if req.principal.is_none()
            && route.pattern == "/auth/password-login"
            && req.origin.is_none()
        {
            return Err(403);
        }
        if let Some(p) = req.principal {
            native_http::check_profile_scope(p, &matched, None)?
        }
        let cap = body_limit::limit(req.method, route.pattern, self.maximum);
        let declared = body_limit::declared(req.length, cap)?;
        let raw = crate::gateway::run_api::read_web_body(body, declared, cap)?;
        if matches!(req.method, "GET" | "HEAD" | "WEBSOCKET") && !raw.is_empty() {
            return Err(400);
        }
        let data = parse_body(&matched, &raw, req.content_type)?;
        if let Some(p) = req.principal {
            native_http::check_profile_scope(p, &matched, data.as_ref())?
        }
        if route.pattern == "/api/config/defaults" {
            return Ok(super::config_defaults::default_config());
        }
        if route.pattern == "/api/health" {
            return Ok(
                json!({"ok":true,"version":env!("CARGO_PKG_VERSION"),"displayVersion":env!("CARGO_PKG_VERSION"),"commit":self.commit,"auth_required":true}),
            );
        }
        if req.method == "WEBSOCKET" {
            super::web_server_chat::strip_credentials(&mut matched.query)
        }
        let call = Invocation {
            request: &matched,
            principal: req.principal,
            json: data.as_ref(),
            raw: &raw,
            content_type: req.content_type,
        };
        if !host.authorize(&call) {
            // Hosts without discovery still serve the built-in, profile-free schema.
            if route.pattern == "/api/config/schema" && !matched.query.contains_key("profile") {
                return Ok(super::web_server_config::default_schema());
            }
            return Err(403);
        }
        let mut response = host.invoke(call).map_err(|status| {
            if (400..=599).contains(&status) {
                status
            } else {
                500
            }
        })?;
        if req.principal.is_none() && route.pattern == "/api/status" {
            status_public::redact_status_for_unverified(&mut response)
        }
        Ok(response)
    }
}
fn parse_body(
    request: &Matched,
    bytes: &[u8],
    content_type: Option<&str>,
) -> Result<Option<Value>, u16> {
    let route = request.route;
    if route.router == "transfer" && route.method == "POST" {
        if bytes.is_empty() {
            return Ok(Some(json!({})));
        }
        let body: Value = serde_json::from_slice(bytes).map_err(|_| 400u16)?;
        if !body.is_object() {
            return Err(400);
        }
        return Ok(Some(body));
    }
    if bytes.is_empty() {
        return if route.required { Err(422) } else { Ok(None) };
    }
    let mime = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if route.body == "ChatImageUpload" && mime == "multipart/form-data" {
        return Ok(None);
    }
    if route.body == "UploadFile" {
        if mime != "multipart/form-data" {
            return Err(415);
        }
        return Ok(None);
    }
    if mime != "application/json" && !mime.ends_with("+json") {
        return if route.body.is_empty() {
            Ok(None)
        } else {
            Err(415)
        };
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| 422u16)?;
    if !route.body.is_empty() && (!value.is_null() || route.required) {
        web_models::validate(route.body, &value).map_err(|_| 422u16)?
    }
    Ok(Some(value))
}

impl App {
    fn state(&self) -> AppState<'_> {
        AppState {
            ui_surface: Some(&self.surface),
            gateway_runner: true,
            auth_required: true,
        }
    }
    /// Offline route catalog. This does not add a public endpoint or grant access.
    pub fn openapi(&self) -> Value {
        let mut paths = json!({});
        for route in self.state().http_routes() {
            let path = route.pattern.replace(":path}", "}");
            paths[path][route.method.to_ascii_lowercase()] = route.operation_schema(self.maximum);
        }
        let mut sockets = json!({});
        for route in
            web_server::routes().filter(|r| r.method == "WEBSOCKET" && self.state().visible(r))
        {
            sockets[route.pattern.replace(":path}", "}")] = route.operation_schema(self.maximum);
        }
        let server =
            super::dashboard_auth::prefix::server_path(&self.prefix).expect("validated prefix");
        json!({
            "openapi": "3.1.0",
            "info": {"title": "Amateras Agent", "version": env!("CARGO_PKG_VERSION")},
            "paths": paths,
            "x-websockets": sockets,
            "servers": [{"url": server}],
            "components": {"schemas": web_models::components()}
        })
    }
}
