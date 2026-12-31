//! The host mints unpredictable ticket material. Store only digests, scoped to one socket.
use super::base::{Principal, Source};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub const TTL_SECONDS: u64 = 30;
#[derive(Default)]
pub struct Tickets(BTreeMap<[u8; 32], (u64, String, Principal)>);
impl Tickets {
    pub fn issue(
        &mut self,
        secret: &str,
        path: &str,
        principal: &Principal,
        now: u64,
    ) -> Result<(), u16> {
        if secret.len() < 32
            || secret.len() > 512
            || !principal.valid()
            || !matches!(principal.source, Source::Session | Source::Native)
            || !path.starts_with("/api/")
        {
            return Err(400);
        }
        self.0.retain(|_, (until, _, _)| *until > now);
        let key: [u8; 32] = Sha256::digest(secret).into();
        if self.0.contains_key(&key) || self.0.len() >= 1024 {
            return Err(409);
        }
        self.0.insert(
            key,
            (
                now.saturating_add(TTL_SECONDS),
                path.into(),
                principal.clone(),
            ),
        );
        Ok(())
    }
    pub fn consume(&mut self, secret: &str, path: &str, now: u64) -> Option<Principal> {
        let key: [u8; 32] = Sha256::digest(secret).into();
        let (until, bound, mut p) = self.0.remove(&key)?;
        if until <= now || path != bound {
            return None;
        }
        p.source = Source::SocketTicket;
        p.local_owner = false;
        Some(p)
    }
}
