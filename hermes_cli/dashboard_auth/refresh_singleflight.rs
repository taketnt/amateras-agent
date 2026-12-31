//! Share a refresh only within a provider and a refresh credential.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
type Entry<T> = Arc<OnceLock<(Instant, Result<T, u16>)>>;
type Flights<T> = BTreeMap<(String, [u8; 32]), Entry<T>>;
#[derive(Default)]
pub struct Refresh<T> {
    entries: Mutex<Flights<T>>,
}
impl<T: Clone> Refresh<T> {
    pub fn coalesce(
        &self,
        provider: &str,
        credential: &str,
        refresh: impl FnOnce() -> Result<T, u16>,
    ) -> Result<T, u16> {
        if credential.is_empty() || provider.is_empty() {
            return Err(401);
        }
        let key = (provider.to_owned(), Sha256::digest(credential).into());
        let flight = {
            let mut map = self.entries.lock().map_err(|_| 503u16)?;
            map.retain(|_, v| {
                v.get().is_none_or(|(started, value)| {
                    started.elapsed() < Duration::from_secs(if value.is_ok() { 30 } else { 5 })
                })
            });
            if map.len() >= 256 && !map.contains_key(&key) {
                return Err(503);
            }
            map.entry(key).or_default().clone()
        };
        flight
            .get_or_init(|| {
                let result = refresh();
                (Instant::now(), result)
            })
            .1
            .clone()
    }
    pub fn forget(&self, provider: &str, credential: &str) -> Result<(), u16> {
        self.entries
            .lock()
            .map_err(|_| 503u16)?
            .remove(&(provider.into(), Sha256::digest(credential).into()));
        Ok(())
    }
}
