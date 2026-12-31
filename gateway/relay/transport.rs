//! Host-owned verified WebSocket protocol. No implicit endpoint, redirect, DNS or credential access.
use crate::{
    gateway::platform_registry::SUPPORTED,
    utils::url_safety::{resolve_http_target, PinnedTarget, Resolver, UrlPolicy},
};
use serde_json::Value;
use std::collections::BTreeMap;
pub fn supported(platform: &str) -> bool {
    SUPPORTED.contains(&platform) && platform != "api_server"
}
pub struct Endpoint {
    url: String,
    target: PinnedTarget,
    bots: BTreeMap<String, String>,
}
impl Endpoint {
    /// The resolver must supply explicitly approved address records. The host must use the
    /// pinned address and original TLS identity, with redirects disabled.
    pub fn approved(
        url: &str,
        allowed: &[String],
        bots: BTreeMap<String, String>,
        resolver: &dyn Resolver,
    ) -> Option<Self> {
        if !allowed.iter().any(|v| v == url)
            || url.contains(['?', '#', '@', '\\'])
            || url.chars().any(|c| c.is_whitespace() || c.is_control())
            || bots.is_empty()
            || bots.iter().any(|(p, b)| {
                !supported(p) || b.trim().is_empty() || b.chars().any(char::is_control)
            })
        {
            return None;
        }
        let https = format!("https://{}", url.strip_prefix("wss://")?);
        let mut policy = UrlPolicy::from_settings(Some(false), None, false);
        policy.public_only = true;
        let target = resolve_http_target(&https, &policy, resolver).ok()?;
        Some(Self {
            url: url.into(),
            target,
            bots,
        })
    }
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn pinned(&self) -> &PinnedTarget {
        &self.target
    }
    pub fn bot(&self, platform: &str) -> Option<&str> {
        self.bots.get(platform).map(String::as_str)
    }
    pub fn platforms(&self) -> impl Iterator<Item = &str> {
        self.bots.keys().map(String::as_str)
    }
}
pub trait RelayTransport {
    fn endpoint(&self) -> &Endpoint;
    fn descriptor_for_platform(&self, platform: &str) -> Option<&Value>;
    fn is_platform_ready(&self, platform: &str) -> bool {
        self.descriptor_for_platform(platform).is_some()
    }
    fn send_outbound(
        &mut self,
        platform: &str,
        action: &Value,
        now: f64,
    ) -> Result<Value, &'static str>;
    fn disconnect(&mut self, code: Option<u16>, now: f64) -> Vec<Value>;
}

crate::native::failure::named! {
    RelayCredentialsMissing: ["ConnectionError", "OSError", "Exception"],
}
