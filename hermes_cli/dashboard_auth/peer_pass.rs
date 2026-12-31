pub const PEER_ACCESS_CONTRACT: u8 = 2;
pub fn is_peer_path(path: &str) -> bool {
    path.starts_with("/api/peer/")
}
