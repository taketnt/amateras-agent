#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalChoice {
    Once,
    Session,
    Always,
    Deny,
}
#[derive(serde::Serialize)]
pub struct ApprovalResult {
    pub choice: ApprovalChoice,
}
