//! Resolve application services at request time, after routing and authentication.
use super::{dashboard_auth::base::Principal, web_server::Matched};
use serde_json::Value;
pub struct Invocation<'a> {
    pub request: &'a Matched,
    pub principal: Option<&'a Principal>,
    pub json: Option<&'a Value>,
    pub raw: &'a [u8],
    pub content_type: Option<&'a str>,
}
pub trait Host {
    /// Opt in to each operation and enforce resource ownership before changing state.
    fn authorize(&self, call: &Invocation<'_>) -> bool;
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16>;
}
pub struct HealthOnly;
impl Host for HealthOnly {
    fn authorize(&self, _: &Invocation<'_>) -> bool {
        false
    }
    fn invoke(&self, _: Invocation<'_>) -> Result<Value, u16> {
        Err(501)
    }
}

impl Invocation<'_> {
    /// Apply defaults only after admission. Keep the original target unchanged.
    pub fn arguments(&self) -> Result<Value, u16> {
        let req = self.request;
        req.validate_params()?;
        let mut fields = req.query.clone();
        fields.extend(req.path.clone());
        let mut result = super::web_routers::_common::bind(req.route.params, &fields)?;
        for (k, v) in &req.path {
            if result.get(k).is_none() {
                result[k] = Value::from(v.as_str())
            }
        }
        if req.route.method == "WEBSOCKET" {
            if let Some(obj) = result.as_object_mut() {
                obj.retain(|key, _| !super::web_server_chat::is_transport_field(key))
            }
        }
        Ok(result)
    }
    /// Bind text fields after the host has parsed the multipart upload.
    pub fn form_arguments(&self, fields: &super::web_server::Fields) -> Result<Value, u16> {
        if self.request.route.body != "UploadFile" {
            return Err(415);
        }
        super::web_routers::_common::bind(self.request.route.form, fields)
    }
}
