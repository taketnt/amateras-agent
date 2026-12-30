#[derive(serde::Serialize)]
pub struct Create<'a> {
    pub request_id: &'a str,
    pub source: Source,
}
#[derive(serde::Serialize)]
pub struct Submit<'a> {
    pub session_id: &'a str,
    pub text: &'a str,
    pub submission_id: &'a str,
}
#[derive(serde::Deserialize)]
pub struct Snapshot {
    pub session_id: String,
    pub running: bool,
    pub last_sequence: u64,
    #[serde(default)]
    pub open_requests: Vec<super::sessions::OpenRequest>,
}
#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Tui,
    Cli,
}
#[derive(serde::Serialize)]
pub struct Approval<'a> {
    pub session_id: &'a str,
    pub execution_generation: u64,
    pub prompt_id: &'a str,
    pub choice: super::server_requests::ApprovalChoice,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include: Option<&'a [u32]>,
}
