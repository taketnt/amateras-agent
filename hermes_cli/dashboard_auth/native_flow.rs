//! Time and client limits for native login. The host verifies PKCE and exact redirect URI.
use std::{collections::BTreeMap, net::IpAddr};
#[derive(Default)]
pub struct Pending<T> {
    entries: BTreeMap<String, (IpAddr, u64, T)>,
}
impl<T> Pending<T> {
    pub fn register(
        &mut self,
        state: String,
        client: IpAddr,
        value: T,
        now: u64,
    ) -> Result<(), u16> {
        self.entries.retain(|_, (_, until, _)| *until > now);
        if state.is_empty() || state.len() > 512 || self.entries.contains_key(&state) {
            return Err(400);
        }
        if self.entries.len() >= 256
            || self
                .entries
                .values()
                .filter(|(ip, _, _)| *ip == client)
                .count()
                >= 8
        {
            return Err(429);
        }
        self.entries
            .insert(state, (client, now.saturating_add(600), value));
        Ok(())
    }
    pub fn take(&mut self, state: &str, client: IpAddr, now: u64) -> Option<T> {
        let (address, until, _) = self.entries.get(state)?;
        if *address != client || *until <= now {
            return None;
        }
        self.entries.remove(state).map(|(_, _, value)| value)
    }
}
