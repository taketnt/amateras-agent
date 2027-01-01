//! Gateway API contract. A route alone never grants access or starts a listener.
use super::{dashboard_auth, web_routers};
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Int,
    Float,
    Bool,
    Str,
    Uuid,
}
#[derive(Debug)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub min: i64,
    pub max: i64,
    pub default: Option<&'static str>,
}
impl Param {
    pub const fn new(name: &'static str, kind: Kind, required: bool) -> Self {
        Self {
            name,
            kind,
            required,
            min: i64::MIN,
            max: i64::MAX,
            default: None,
        }
    }
    pub const fn range(mut self, min: i64, max: i64) -> Self {
        self.min = min;
        self.max = max;
        self
    }
    pub fn accepts(&self, s: &str) -> bool {
        match self.kind {
            Kind::Int => s
                .parse::<i64>()
                .is_ok_and(|v| (self.min..=self.max).contains(&v)),
            Kind::Float => s.parse::<f64>().is_ok_and(f64::is_finite),
            Kind::Bool => matches!(
                s.to_ascii_lowercase().as_str(),
                "1" | "yes" | "true" | "on" | "y" | "t" | "0" | "no" | "false" | "off" | "n" | "f"
            ),
            Kind::Uuid => {
                s.len() == 36
                    && s.bytes().enumerate().all(|(i, b)| {
                        if matches!(i, 8 | 13 | 18 | 23) {
                            b == b'-'
                        } else {
                            b.is_ascii_hexdigit()
                        }
                    })
            }
            Kind::Str => !s.chars().any(char::is_control),
        }
    }
}
#[derive(Debug)]
pub struct Route {
    pub router: &'static str,
    pub form: &'static [Param],
    pub method: &'static str,
    pub pattern: &'static str,
    pub operation: &'static str,
    pub surface: &'static str,
    pub body: &'static str,
    pub required: bool,
    pub params: &'static [Param],
}
impl Route {
    pub const fn new(method: &'static str, pattern: &'static str, operation: &'static str) -> Self {
        Self {
            method,
            pattern,
            operation,
            router: "",
            form: &[],
            surface: "",
            body: "",
            required: false,
            params: &[],
        }
    }
    pub const fn router(mut self, name: &'static str) -> Self {
        self.router = name;
        self
    }
    pub const fn form(mut self, fields: &'static [Param]) -> Self {
        self.form = fields;
        self
    }
    pub const fn surface(mut self, s: &'static str) -> Self {
        self.surface = s;
        self
    }
    pub const fn body(mut self, s: &'static str, required: bool) -> Self {
        self.body = s;
        self.required = required;
        self
    }
    pub const fn params(mut self, p: &'static [Param]) -> Self {
        self.params = p;
        self
    }
    fn captures(&self, path: &str) -> Option<Fields> {
        let Some((prefix, _)) = self.pattern.split_once('{') else {
            return (self.pattern == path).then(Fields::new);
        };
        if !path.starts_with(prefix) {
            return None;
        }
        let mut rest = path;
        let mut captures = Fields::new();
        let mut pattern = self.pattern;
        while let Some((literal, tail)) = pattern.split_once('{') {
            rest = rest.strip_prefix(literal)?;
            let (name, after) = tail.split_once('}')?;
            let (key, len) = if let Some(k) = name.strip_suffix(":path") {
                (k, rest.strip_suffix(after)?.len())
            } else {
                (name, rest.find('/').unwrap_or(rest.len()))
            };
            let value = &rest[..len];
            if value.is_empty() || captures.insert(key.into(), value.into()).is_some() {
                return None;
            }
            rest = &rest[len..];
            pattern = after;
        }
        (rest == pattern).then_some(captures)
    }
}
pub type Fields = BTreeMap<String, String>;
pub const GROUPS: &[&[Route]] = &[
    web_routers::files::ROUTER,
    web_routers::report_export::ROUTER,
    web_routers::uploads::ROUTER,
    web_routers::desktop_plugins::ROUTER,
    web_routers::git::ROUTER,
    web_routers::linear::ROUTER,
    web_routers::local_models::ROUTER,
    web_routers::status::ROUTER,
    web_routers::actions::ROUTER,
    web_routers::audio::ROUTER,
    web_routers::display::ROUTER,
    web_routers::actions::STATUS_ROUTER,
    web_routers::sessions::LIST_ROUTER,
    web_routers::profiles::SESSIONS_ROUTER,
    web_routers::sessions::SEARCH_ROUTER,
    web_routers::memory_providers::ROUTER,
    web_routers::memory_pending::ROUTER,
    web_routers::config_env::CONFIG_ROUTER,
    web_routers::models::ROUTER,
    web_routers::config_env::ROUTER,
    web_routers::messaging::ROUTER,
    web_routers::messaging_relay::ROUTER,
    web_routers::oauth::ROUTER,
    web_routers::sessions::MANAGE_ROUTER,
    web_routers::status::LOGS_ROUTER,
    web_routers::cron::ROUTER,
    web_routers::mcp::ROUTER,
    web_routers::ops::ROUTER,
    web_routers::transfer::ROUTER,
    web_routers::skills::HUB_ROUTER,
    web_routers::profiles::ROUTER,
    web_routers::skills::ROUTER,
    web_routers::tools::ROUTER,
    web_routers::analytics::ROUTER,
    web_routers::chat_ws::ROUTER,
    web_routers::chat_workspaces::ROUTER,
    web_routers::dashboard_ui::ROUTER,
    web_routers::webapp::ROUTER,
    web_routers::webapp_relay_proxy::ROUTER,
    web_routers::peer::ROUTER,
    web_routers::room_link::ROUTER,
    web_routers::delegation::ROUTER,
    web_routers::webapp_access::ROUTER,
    web_routers::ui_preferences::ROUTER,
    web_routers::gateway_connections::ROUTER,
    web_routers::gateway_connections_reach::ROUTER,
    dashboard_auth::routes::ROUTER,
    web_routers::backend_migration::ROUTER,
];
pub fn routes() -> impl Iterator<Item = &'static Route> {
    GROUPS.iter().flat_map(|group| group.iter())
}
pub struct Matched {
    pub route: &'static Route,
    pub path: Fields,
    pub query: Fields,
}
impl Matched {
    pub fn validate_params(&self) -> Result<(), u16> {
        for p in self.route.params {
            let value = self.path.get(p.name).or_else(|| self.query.get(p.name));
            if value.map_or(p.required, |s| !p.accepts(s)) {
                return Err(422);
            }
        }
        if self.path.keys().any(|k| self.query.contains_key(k)) {
            return Err(400);
        }
        Ok(())
    }
}
pub fn resolve(method: &str, target: &str, prefix: &str) -> Result<Matched, u16> {
    let (path, query) = web_routers::_common::parse_target(target, prefix)?;
    let mut status = 404;
    for route in routes() {
        if (method == "WEBSOCKET") != (route.method == "WEBSOCKET") {
            continue;
        }
        let Some(fields) = route.captures(&path) else {
            continue;
        };
        if method != route.method {
            status = 405;
            continue;
        }
        return Ok(Matched {
            route,
            path: fields,
            query,
        });
    }
    Err(status)
}

impl Param {
    pub const fn fallback(mut self, value: &'static str) -> Self {
        self.default = Some(value);
        self
    }
    pub fn decode(&self, s: &str) -> Option<serde_json::Value> {
        use serde_json::Value;
        if !self.accepts(s) {
            return None;
        }
        Some(match self.kind {
            Kind::Int => Value::from(s.parse::<i64>().ok()?),
            Kind::Bool => Value::Bool(matches!(
                s.to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on" | "y" | "t"
            )),
            Kind::Float => Value::from(s.parse::<f64>().ok()?),
            Kind::Str | Kind::Uuid => Value::from(s),
        })
    }
    fn parameter(&self, path: bool) -> serde_json::Value {
        use serde_json::json;
        let mut schema = match self.kind {
            Kind::Int => {
                json!({"type":"integer","format":"int64","minimum":self.min,"maximum":self.max})
            }
            Kind::Bool => json!({"type":"boolean"}),
            Kind::Float => json!({"type":"number"}),
            Kind::Str => json!({"type":"string"}),
            Kind::Uuid => json!({"type":"string","format":"uuid"}),
        };
        if let Some(value) = self.default.and_then(|s| self.decode(s)) {
            schema["default"] = value
        }
        json!({"in":if path{"path"}else{"query"},"name":self.name,"required":path||self.required,"schema":schema})
    }
}

impl Route {
    fn parameters(&self) -> Vec<serde_json::Value> {
        let mut parameters = Vec::new();
        let mut paths = Vec::new();
        for part in self.pattern.split('{').skip(1) {
            let Some((raw, _)) = part.split_once('}') else {
                continue;
            };
            let key = raw.trim_end_matches(":path");
            paths.push(key);
            let plain = Param::new(key, Kind::Str, true);
            let mut field = self
                .params
                .iter()
                .find(|p| p.name == key)
                .unwrap_or(&plain)
                .parameter(true);
            if key != raw {
                field["x-capture-path"] = true.into()
            }
            parameters.push(field);
        }
        parameters.extend(
            self.params
                .iter()
                .filter(|p| !paths.contains(&p.name))
                .map(|p| p.parameter(false)),
        );
        parameters
    }
    fn multipart_schema(&self) -> serde_json::Value {
        use serde_json::json;
        let mut properties = json!({"file":{"type":"string","format":"binary"}});
        let mut required = vec!["file"];
        for field in self.form {
            properties[field.name] = field.parameter(false)["schema"].take();
            if field.required {
                required.push(field.name)
            }
        }
        json!({"type":"object","properties":properties,"required":required})
    }
    pub fn operation_schema(&self, maximum: usize) -> serde_json::Value {
        use serde_json::json;
        let mut op = json!({
           "operationId":format!("{}_{}_{}",self.router,self.operation,self.method.to_ascii_lowercase()),
           "tags":[self.router],
           "x-handler":self.operation,
           "x-auth-required":!dashboard_auth::public_paths::anonymous(self.method,self.pattern),
           "x-local-owner-required":dashboard_auth::middleware::requires_local_owner(self.pattern),
           "x-max-body-bytes":dashboard_auth::body_limit::request_limit(self,maximum),
           "parameters":self.parameters(),
           "responses":{"default":{"description":"Gateway or host response"}}
        });
        if let Some(key) = dashboard_auth::native_http::collection_selector(self) {
            op["x-scoped-profile-selector"] = json!(key);
        }
        if !self.body.is_empty() {
            let (mime, body) = if self.body == "UploadFile" {
                ("multipart/form-data", self.multipart_schema())
            } else {
                (
                    "application/json",
                    super::web_models::request_schema(self.body, self.required),
                )
            };
            op["requestBody"] =
                json!({"required":self.required,"content":{(mime):{"schema":body}}});
            if self.body == "ChatImageUpload" {
                op["requestBody"]["content"]["multipart/form-data"] =
                    json!({"schema":self.multipart_schema()});
            }
        }
        op
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("GATEWAY_HEALTH_TIMEOUT", InputType::Number, Some("1")),
        Input::new("GATEWAY_HEALTH_URL", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        dashboard_basic_auth ["dashboard", "basic_auth"],
        plugins_disabled ["plugins", "disabled"],
    }
    DashCfg {
        replay_coalesce_deltas,
    }
}

pub fn matches_query_token_api_paths(value: &str) -> bool {
    matches!(value, "/api/files/download")
}

pub const DESKTOP_MCP_DISCOVERY_DELAY_S: f64 = 1.0;
pub const DASHBOARD_HEALTH_WINDOW_SECONDS: f64 = 300.0;
pub const DASHBOARD_SELFTEST_INTERVAL_SECONDS: f64 = 60.0;
pub const GATEWAY_HEALTH_TIMEOUT_MAX: f64 = 1.0;
pub const MANAGED_FILE_MAX_BYTES: usize = 100 * 1024 * 1024;
pub const UPLOAD_CHUNK_BYTES: usize = 1024 * 1024;
pub const GATEWAY_RESTART_COOLDOWN_SECONDS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        dashboard || {},
        plugins || {},
    }
}

crate::native::inputs::required! {
    Message {
        type_field ["type"],
    }
    Scope {
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    StartKwargs {
        profile_homes ["profile_homes"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ba {
        username,
    }
}

crate::native::inputs::assign! {
    StartKwargs {
        set_profile_gate ["profile_gate"],
        set_profile_homes ["profile_homes"],
    }
}

crate::native::inputs::checks! {
    Ba {
        has_username ["username"] truthy,
    }
}
