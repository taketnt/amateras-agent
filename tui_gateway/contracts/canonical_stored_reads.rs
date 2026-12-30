#[derive(serde::Serialize)]
pub struct Transcript<'a> {
    pub session_id: &'a str,
    pub limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<&'a str>,
}
