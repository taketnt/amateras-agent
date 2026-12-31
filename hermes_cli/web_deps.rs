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
