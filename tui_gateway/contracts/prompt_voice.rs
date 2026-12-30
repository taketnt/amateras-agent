#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PromptSubmitStatus {
    Streaming,
    Queued,
    Steered,
    Redirected,
    Cancelled,
}
