#[derive(serde::Serialize)]
pub struct SessionParams<'a> {
    pub session_id: &'a str,
}
