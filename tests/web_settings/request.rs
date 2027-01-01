use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    web_deps::Host,
    web_routers::_common::ProfileSettings,
    web_server_app::{App, Request},
};
use serde_json::Value;
pub fn request(
    h: &impl Host,
    method: &str,
    path: &str,
    profile: Option<&str>,
    body: Value,
) -> Result<Value, u16> {
    let origin = "https://app.example";
    let p = Principal {
        user: "owner".into(),
        provider: "local".into(),
        profile: profile.map(str::to_owned),
        source: Source::Session,
        local_owner: true,
    };
    let bytes = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    App::new(origin, "", 65536, "webapp").unwrap().dispatch(
        Request {
            method,
            target: &format!("/api/{path}"),
            host: "app.example",
            origin: Some(origin),
            length: None,
            content_type: (!bytes.is_empty()).then_some("application/json"),
            principal: Some(&p),
        },
        bytes.as_bytes(),
        h,
    )
}
pub fn get(h: &impl Host, path: &str) -> Result<Value, u16> {
    request(h, "GET", path, None, Value::Null)
}
pub fn put(h: &impl Host, path: &str, v: Value) -> Result<Value, u16> {
    request(h, "PUT", path, None, v)
}
pub struct Unavailable(pub u16);
impl ProfileSettings for Unavailable {
    fn managed(&self) -> bool {
        self.0 == 409
    }
    fn load(&self) -> Result<Value, u16> {
        if self.0 == 503 {
            Err(503)
        } else {
            Ok(serde_json::json!({}))
        }
    }
    fn replace(&self, _: &Value, _: &Value) -> Result<(), u16> {
        Err(self.0)
    }
}
