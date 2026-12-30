#[derive(serde::Serialize, Default)]
pub struct ClientHello {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<super::liveness::ClientCapabilities>,
    pub watermarks: std::collections::BTreeMap<String, u64>,
    pub session_epochs: std::collections::BTreeMap<String, String>,
}
