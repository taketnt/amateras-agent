//! Recovery budget per provider login. The caller performs any authorized refresh.
#[derive(Default)]
pub struct Episode {
    key: Option<(String, String)>,
    last: Option<f64>,
    refresh: u8,
    adopt: u8,
    backoff: usize,
}
#[derive(PartialEq, Debug)]
pub enum Action {
    Adopt,
    Refresh,
    Wait(u64),
    Stop,
}
pub fn key_was_judged(reason: &str) -> bool {
    !matches!(
        reason,
        "timeout" | "rate_limit" | "overloaded" | "server_error"
    )
}
impl Episode {
    pub fn end(&mut self) {
        *self = Self::default()
    }
    pub fn next(
        &mut self,
        provider: &str,
        id: &str,
        now: f64,
        peer_changed: bool,
        temporary: bool,
    ) -> Action {
        if provider.is_empty() || id.is_empty() || !now.is_finite() {
            return Action::Stop;
        }
        if self
            .last
            .is_none_or(|last| now < last || now - last >= 120.)
            || self
                .key
                .as_ref()
                .is_none_or(|(p, k)| p != provider || k != id)
        {
            self.end();
            self.key = Some((provider.into(), id.into()))
        }
        self.last = Some(now);
        if peer_changed && self.adopt < 2 {
            self.adopt += 1;
            return Action::Adopt;
        }
        if temporary {
            if let Some(delay) = [5, 15, 30].get(self.backoff) {
                self.backoff += 1;
                return Action::Wait(*delay);
            }
            return Action::Stop;
        }
        if self.refresh < 2 {
            self.refresh += 1;
            Action::Refresh
        } else {
            Action::Stop
        }
    }
}

crate::native::records::record! {
    pub struct AuthRefresh {
        refreshed: bool,
        notes: Vec<(String, String)> => [],
    }
}
