#[derive(serde::Deserialize)]
pub struct RoomActor {
    pub kind: String,
    pub id: String,
    pub profile: Option<String>,
    pub display_name: Option<String>,
    pub connection_id: Option<String>,
}
