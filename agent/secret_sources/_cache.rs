//! Profile-local in-memory cache. Callers must invalidate on logout.
use super::base::{ErrorKind, Values};
use std::collections::BTreeMap;
#[derive(Default)]
pub struct Cache(BTreeMap<(String, String), (f64, Values)>);
impl Cache {
    pub fn clear(&mut self, profile: &str) {
        self.0.retain(|(p, _), _| p != profile)
    }
    pub fn resolve(
        &mut self,
        profile: &str,
        source: &str,
        now: f64,
        ttl: f64,
        fetch: impl FnOnce() -> Result<Values, ErrorKind>,
    ) -> Result<(Values, bool), ErrorKind> {
        if profile.trim().is_empty()
            || source.trim().is_empty()
            || !now.is_finite()
            || !ttl.is_finite()
        {
            return Err(ErrorKind::NotConfigured);
        }
        let key = (profile.into(), source.into());
        if let Some((at, values)) = self.0.get(&key) {
            if now >= *at && now - *at < ttl {
                return Ok((values.clone(), false));
            }
        }
        match fetch() {
            Ok(values) if !values.is_empty() => {
                if ttl > 0. {
                    self.0.insert(key, (now, values.clone()));
                } else {
                    self.0.remove(&key);
                }
                Ok((values, false))
            }
            Ok(_) => {
                self.0.remove(&key);
                Err(ErrorKind::EmptyValue)
            }
            Err(e) if e.temporary() && ttl > 0. => self
                .0
                .get(&key)
                .filter(|(t, _)| *t <= now)
                .map(|(_, v)| (v.clone(), true))
                .ok_or(e),
            Err(e) => {
                self.0.remove(&key);
                Err(e)
            }
        }
    }
}

crate::native::records::record! {
    pub struct CachedFetch {
        secrets: std::collections::BTreeMap<String, String>,
        fetched_at: f64,
    }
}
