#[derive(serde::Serialize, Default)]
pub struct ClientCapabilities {
    pub server_requests: bool,
}
#[derive(serde::Deserialize)]
pub struct ClientCapabilitiesResult {
    pub server_requests: Vec<String>,
}
