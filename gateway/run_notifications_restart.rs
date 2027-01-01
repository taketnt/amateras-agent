//! Replay only the marker observed by this boot, never a subsequent request.
use super::{
    delivery_ledger::is_reconnect_only,
    restart_notice::planned_restart_marker_path,
    run_notifications_update::{file_age, marker_metadata, read_marker, target},
    run_shutdown_home_notice::Target,
};
use serde_json::Value;
use std::path::Path;

pub const NOTICE_TTL_SECONDS: f64 = 1800.;
pub enum RestartDecision {
    Wait,
    Discard,
    Notify {
        destination: Target,
        metadata: Value,
        message_key: &'static str,
    },
}
#[derive(Default)]
pub struct RestartNotices {
    booted: bool,
    claimed: Option<String>,
    in_flight: bool,
    finished: bool,
}
impl RestartNotices {
    pub fn replay_pending(&self, home: &Path, restarting: bool, draining: bool) -> bool {
        self.booted
            && !restarting
            && !draining
            && (planned_restart_marker_path(home).exists()
                || (!self.finished
                    && self.claimed.is_some()
                    && home.join(".restart_notify.json").exists()))
    }
    pub fn plan(
        &mut self,
        home: &Path,
        epoch: f64,
        replay: bool,
        resolve: &dyn Fn(&str) -> Option<String>,
        enabled: impl FnOnce(&Target) -> bool,
        ready: impl FnOnce(&Target) -> bool,
    ) -> RestartDecision {
        if self.in_flight || self.finished || (replay && !self.booted) {
            return RestartDecision::Wait;
        }
        self.booted = true;
        let path = home.join(".restart_notify.json");
        let Some((raw, d)) = read_marker(&path) else {
            return RestartDecision::Wait;
        };
        if replay || self.claimed.is_some() {
            if self.claimed.as_ref() != Some(&raw) {
                return RestartDecision::Wait;
            }
        } else {
            self.claimed = Some(raw);
        }
        let t = target(&d, false, resolve);
        if file_age(&path, epoch).is_none_or(|age| age > NOTICE_TTL_SECONDS)
            || t.as_ref().is_none_or(|t| !enabled(t))
        {
            self.finished = true;
            return RestartDecision::Discard;
        }
        let Some(destination) = t else {
            return RestartDecision::Discard;
        };
        if !ready(&destination) {
            return RestartDecision::Wait;
        }
        self.in_flight = true;
        RestartDecision::Notify {
            destination,
            metadata: marker_metadata(&d),
            message_key: "gateway.startup.restarted",
        }
    }
    /// A cancelled or reconnect-only delivery remains eligible for replay.
    /// Return true only if the acknowledged marker is still the one on disk.
    pub fn settle(&mut self, home: &Path, result: Option<Result<(), &str>>) -> bool {
        if !std::mem::take(&mut self.in_flight) {
            return false;
        }
        self.finished = match result {
            None => false,
            Some(Ok(())) => true,
            Some(Err(e)) => !is_reconnect_only(e),
        };
        self.finished
            && read_marker(&home.join(".restart_notify.json"))
                .is_some_and(|(s, _)| Some(&s) == self.claimed.as_ref())
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        chat_id,
        delivered_via_upstream_relay,
        platform,
        thread_id,
    }
}

pub const RESTART_NOTICE_TTL_SECONDS: usize = 30 * 60;

crate::native::inputs::checks! {
    Data {
        delivered_via_upstream_relay_is_true ["delivered_via_upstream_relay"] eq => true,
    }
}
