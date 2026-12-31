//! Principal supplied by a trusted verifier. Never populate from request parameters.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Source {
    Session,
    Bearer,
    Native,
    Peer,
    RoomGrant,
    Activation,
    SocketTicket,
    Webhook,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Principal {
    pub provider: String,
    pub user: String,
    pub profile: Option<String>,
    pub source: Source,
    pub local_owner: bool,
}
impl Principal {
    pub fn valid(&self) -> bool {
        [&self.user, &self.provider]
            .into_iter()
            .chain(self.profile.iter())
            .all(|s| {
                !s.is_empty() && s.len() <= 512 && s.trim() == s && !s.chars().any(char::is_control)
            })
    }
}
