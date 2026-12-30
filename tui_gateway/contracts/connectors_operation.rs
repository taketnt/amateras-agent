#[derive(serde::Deserialize)]
pub struct ConnectionRequestPayload {
    pub op_id: String,
    pub seq: u64,
    pub deadline_at: f64,
    pub timeout_seconds: f64,
    pub targets: Vec<serde_json::Value>,
    pub tool_call_id: Option<String>,
}
