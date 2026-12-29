//! Failure cooldowns use monotonic time locally and wall time across restarts.
use super::compaction::summary::is_hygiene_preagent_only_cooldown;

pub const SUMMARY_FAILURE_COOLDOWN_SECONDS: f64 = 600.;
#[derive(Clone, Copy)]
pub struct Clock {
    pub wall: f64,
    pub mono: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Cooldown {
    pub until: f64,
    pub error: Option<String>,
}

pub trait CooldownStore {
    type Error;
    fn read(&mut self, session: &str, now: f64) -> Result<Option<Cooldown>, Self::Error>;
    fn record(&mut self, session: &str, row: Cooldown) -> Result<(), Self::Error>;
    fn clear(&mut self, session: &str) -> Result<(), Self::Error>;
}

#[derive(Default)]
pub struct ContextCompressor {
    session: String,
    deadline: f64,
    pub last_summary_error: Option<String>,
    pub persist_failed: bool,
    pub authoritative: Option<bool>,
    pub timeout_failures: usize,
    pub truncation_failures: usize,
}
impl ContextCompressor {
    pub fn new(session: impl Into<String>) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }
    pub fn get_active_compression_failure_cooldown<S: CooldownStore>(
        &mut self,
        now: Clock,
        refresh: bool,
        store: Option<&mut S>,
    ) -> Option<Cooldown> {
        if refresh {
            self.authoritative = None;
        }
        let remaining = self.deadline - now.mono;
        let local = (remaining > 0.).then(|| Cooldown {
            until: now.wall + remaining,
            error: self.last_summary_error.clone(),
        });
        if (!refresh && local.is_some()) || self.session.is_empty() {
            return local;
        }
        let Some(store) = store else {
            return local;
        };
        let Ok(row) = store.read(&self.session, now.wall) else {
            if refresh {
                self.authoritative = Some(false);
            }
            return local;
        };
        if refresh {
            self.authoritative = Some(true);
        }
        let Some(row) = row.filter(|r| r.until > now.wall) else {
            if refresh {
                if self.persist_failed && local.is_some() {
                    return local;
                }
                self.deadline = 0.;
                self.last_summary_error = None;
            }
            return None;
        };
        if is_hygiene_preagent_only_cooldown(row.error.as_deref()) {
            self.deadline = 0.;
            self.last_summary_error = None;
            return None;
        }
        self.deadline = now.mono + (row.until - now.wall);
        self.last_summary_error = row.error.clone();
        self.persist_failed = false;
        Some(row)
    }
    pub fn record_compression_failure_cooldown<S: CooldownStore>(
        &mut self,
        now: Clock,
        duration: f64,
        error: Option<String>,
        store: Option<&mut S>,
    ) {
        self.deadline = self.deadline.max(now.mono + duration);
        self.last_summary_error = error.clone();
        if let Some(store) = store.filter(|_| !self.session.is_empty()) {
            self.persist_failed = store
                .record(
                    &self.session,
                    Cooldown {
                        until: now.wall + (self.deadline - now.mono).max(0.),
                        error,
                    },
                )
                .is_err();
        }
    }
    pub fn clear_compression_failure_cooldown<S: CooldownStore>(
        &mut self,
        cancelled: bool,
        store: Option<&mut S>,
    ) {
        if cancelled {
            return;
        }
        self.deadline = 0.;
        self.last_summary_error = None;
        self.persist_failed = false;
        self.timeout_failures = 0;
        self.truncation_failures = 0;
        if let Some(store) = store.filter(|_| !self.session.is_empty()) {
            let _ = store.clear(&self.session);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Db {
        row: Option<Cooldown>,
        fail: bool,
    }
    impl CooldownStore for Db {
        type Error = ();
        fn read(&mut self, _: &str, _: f64) -> Result<Option<Cooldown>, ()> {
            if self.fail {
                Err(())
            } else {
                Ok(self.row.clone())
            }
        }
        fn record(&mut self, _: &str, row: Cooldown) -> Result<(), ()> {
            if self.fail {
                return Err(());
            }
            self.row = Some(row);
            Ok(())
        }
        fn clear(&mut self, _: &str) -> Result<(), ()> {
            self.row = None;
            Ok(())
        }
    }
    const NOW: Clock = Clock {
        wall: 100.,
        mono: 20.,
    };
    #[test]
    fn refresh_distinguishes_empty_from_unavailable() {
        let mut db = Db {
            fail: true,
            row: None,
        };
        let mut c = ContextCompressor::new("a");
        c.record_compression_failure_cooldown(NOW, 60., None, Some(&mut db));
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_some());
        assert_eq!(c.authoritative, Some(false));
        db.fail = false;
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_some());
        assert_eq!(c.authoritative, Some(true));
        c.record_compression_failure_cooldown(NOW, 15., Some("later".into()), Some(&mut db));
        assert_eq!(db.row.as_ref().unwrap().until, 160.);
        db.row = None;
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_none());
    }
    #[test]
    fn cancelled_cannot_clear_and_hygiene_is_separate() {
        let mut db = Db::default();
        let mut c = ContextCompressor::new("a");
        c.record_compression_failure_cooldown(NOW, 90., None, Some(&mut db));
        c.clear_compression_failure_cooldown(true, Some(&mut db));
        db.row.as_mut().unwrap().error = Some("Session hygiene compression timed out".into());
        assert!(c
            .get_active_compression_failure_cooldown(NOW, true, Some(&mut db))
            .is_none());
        assert_eq!(c.deadline, 0.);
        c.clear_compression_failure_cooldown(false, Some(&mut db));
        assert!(db.row.is_none());
    }
}
