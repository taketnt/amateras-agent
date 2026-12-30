#[derive(serde::Deserialize)]
pub struct ConfigGet {
    pub value: Option<serde_json::Value>,
    pub key: Option<String>,
    pub scope: Option<String>,
    pub options: Option<Vec<String>>,
}
