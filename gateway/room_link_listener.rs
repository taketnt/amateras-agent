//! Select a configured API endpoint or a dedicated local room-grant listener.
use super::platforms::shared_ingress::listener_base_url;
use serde_json::{json, Value};
pub const TARGET_VERB: &str = "room-link-target";
pub trait RoomEndpoint {
    fn host(&self) -> &str;
    fn port(&self) -> u16;
    fn disconnect(&mut self);
    fn recover_api_turns(&mut self);
}
pub struct RoomRuntime<T> {
    pub configured: Option<T>,
    pub room_link_adapter: Option<T>,
    pub failed: bool,
}
impl<T: RoomEndpoint> RoomRuntime<T> {
    pub fn api_adapters(&self) -> impl Iterator<Item = &T> {
        self.configured.iter().chain(self.room_link_adapter.iter())
    }
    pub fn internal(&self) -> Option<(&'static str, &T)> {
        self.room_link_adapter.as_ref().map(|a| ("api_server", a))
    }
    pub fn ensure_room_runtime<R>(
        &mut self,
        connect: impl FnOnce() -> Result<T, T>,
        ensure_hosted_service: impl FnOnce(&Self) -> R,
    ) -> R {
        if self.configured.is_none() && self.room_link_adapter.is_none() && !self.failed {
            match connect() {
                Ok(mut a)
                    if a.host()
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
                        && a.port() != 0 =>
                {
                    a.recover_api_turns();
                    self.room_link_adapter = Some(a);
                }
                Ok(mut a) | Err(mut a) => {
                    a.disconnect();
                    self.failed = true
                }
            }
        }
        ensure_hosted_service(self)
    }
    pub fn target_verb(&self) -> Value {
        let base = self
            .api_adapters()
            .next()
            .and_then(|a| listener_base_url(Some(a.host()), a.port()));
        json!({"base":base})
    }
}
