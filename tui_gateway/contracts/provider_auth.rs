#[derive(serde::Deserialize)]
pub struct ProviderAuthChangedPayload {
    pub provider: String,
    pub provider_label: String,
    pub status: Status,
    pub cli_command: String,
    pub checked_at: f64,
    pub reason: Option<String>,
    pub detail: Option<String>,
    pub profile: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Healthy,
    Stale,
    Absent,
}
