#[derive(serde::Deserialize)]
pub struct RuntimeDescribe {
    pub instance_id: String,
    pub profile_id: String,
    pub authority_epoch: u64,
    pub capabilities: Vec<String>,
    pub session_create: SessionCreateDescriptor,
}
#[derive(serde::Deserialize)]
pub struct SessionCreateDescriptor {
    pub sources: Vec<String>,
    pub parameters: Vec<String>,
}
impl RuntimeDescribe {
    pub fn supports_tui(&self) -> bool {
        !self.instance_id.is_empty()
            && !self.profile_id.is_empty()
            && self.session_create.sources.iter().any(|s| s == "tui")
            && ["durable-admission-v1", "local-cli-create-v1"]
                .iter()
                .all(|c| self.capabilities.iter().any(|s| s == c))
    }
}
#[derive(serde::Serialize)]
pub struct Cancel<'a> {
    pub session_id: &'a str,
    pub admission_id: &'a str,
}
