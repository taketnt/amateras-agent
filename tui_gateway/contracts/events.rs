#[derive(serde::Deserialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: String,
    pub session_id: Option<String>,
    pub payload: serde_json::Value,
}
#[derive(serde::Deserialize)]
pub struct MessageDelta {
    pub text: String,
    pub turn_id: Option<String>,
    pub offset: Option<u64>,
}
#[derive(serde::Deserialize)]
pub struct ApprovalRequest {
    pub prompt_id: String,
    pub execution_generation: u64,
    pub command: Option<String>,
    pub description: Option<String>,
}
