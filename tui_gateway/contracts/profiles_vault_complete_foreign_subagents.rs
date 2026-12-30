#[derive(serde::Deserialize)]
pub struct ProfileCanonicalSession {
    pub id: String,
    pub resolved_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub message_count: u64,
}
