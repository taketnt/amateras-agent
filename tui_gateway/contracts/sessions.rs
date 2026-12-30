#[derive(serde::Deserialize)]
pub struct OpenRequest {
    pub id: String,
    pub method: String,
    pub params: serde_json::Value,
}
