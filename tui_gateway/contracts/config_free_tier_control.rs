#[derive(serde::Deserialize)]
pub struct SessionControlSnapshot {
    pub revision: String,
    pub updated_at: f64,
    pub goal: Option<serde_json::Value>,
    pub heartbeat: Option<serde_json::Value>,
    pub r#loop: Option<serde_json::Value>,
}
