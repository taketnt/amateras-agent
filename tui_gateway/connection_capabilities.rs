use super::contracts::registry::{Kind, CONTRACTS};
use serde_json::{json, Value};
#[derive(Default)]
pub struct Declaration {
    pub server_requests: bool,
    pub client: Option<Value>,
}
impl Declaration {
    pub fn apply(&mut self, p: &Value) -> Value {
        if let Some(enabled) = p["server_requests"].as_bool() {
            self.server_requests = enabled
        }
        if let Some(client) = p.get("client") {
            self.client = Some(client.clone())
        }
        let names = CONTRACTS
            .iter()
            .filter(|c| c.kind == Kind::ServerRequest)
            .map(|c| c.name)
            .collect::<Vec<_>>();
        json!({"server_requests":names,"client_activity":true,"client_activity_connection":true,"declines_not_shown":true})
    }
}
