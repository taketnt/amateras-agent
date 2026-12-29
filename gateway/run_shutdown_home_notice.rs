//! Plans are profile and thread scoped. The caller reports actual delivery separately.
use super::{
    restart_loop_guard::{self, GuardConfig},
    restart_notice,
};
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Target {
    pub profile: Option<String>,
    pub platform: String,
    pub chat_id: String,
    pub thread_id: Option<String>,
}
pub struct Channel {
    pub target: Target,
    pub adapter_ready: bool,
    pub notice_allowed: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    InChatRestart,
    PlannedTakeover,
    DrainSuppressed,
    RestartLoop,
}
#[derive(Default)]
pub struct Shutdown {
    pub restart_requested: bool,
    pub has_restart_source: bool,
    pub planned_takeover: bool,
    pub suppress_notification: bool,
}
pub struct HomeNotice {
    home: PathBuf,
    restart: bool,
    skip: Option<Skip>,
    checked: bool,
    sent: bool,
    settled: bool,
    pending: BTreeSet<Target>,
    confirmed: BTreeSet<Target>,
}
impl HomeNotice {
    pub fn prepare(
        process_home: &Path,
        stop: &Shutdown,
        now: f64,
        config: GuardConfig,
    ) -> io::Result<Self> {
        let skip = if stop.restart_requested && stop.has_restart_source {
            Some(Skip::InChatRestart)
        } else if stop.planned_takeover {
            Some(Skip::PlannedTakeover)
        } else if stop.suppress_notification {
            Some(Skip::DrainSuppressed)
        } else if restart_loop_guard::notice_loop_tripped(process_home, now, config)? {
            Some(Skip::RestartLoop)
        } else {
            None
        };
        Ok(Self {
            home: process_home.into(),
            restart: stop.restart_requested,
            skip,
            checked: skip.is_none() || skip == Some(Skip::RestartLoop),
            sent: false,
            settled: false,
            pending: BTreeSet::new(),
            confirmed: BTreeSet::new(),
        })
    }
    pub fn skip_reason(&self) -> Option<Skip> {
        self.skip
    }
    pub fn targets(
        &mut self,
        channels: &[Channel],
        notified: &BTreeSet<Target>,
        delivered: &BTreeSet<Target>,
    ) -> Vec<Target> {
        if self.settled {
            return vec![];
        }
        let mut targets = vec![];
        for c in channels {
            let t = &c.target;
            if t.chat_id.is_empty() {
                continue;
            }
            if delivered.contains(t) {
                self.sent = true;
                continue;
            }
            if self.skip.is_none()
                && c.adapter_ready
                && c.notice_allowed
                && !notified.contains(t)
                && !self.confirmed.contains(t)
                && self.pending.insert(t.clone())
            {
                targets.push(t.clone())
            }
        }
        targets
    }
    pub fn acknowledge(&mut self, target: &Target, success: bool) -> bool {
        if self.settled || !self.pending.remove(target) {
            return false;
        }
        if success {
            self.confirmed.insert(target.clone());
            self.sent = true;
        }
        true
    }
    pub fn settle_home_online_notice_debt(&mut self, now: f64) -> io::Result<()> {
        if self.settled {
            return Ok(());
        }
        if !self.pending.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "home deliveries pending",
            ));
        }
        if self.sent {
            if !self.restart {
                restart_notice::write_planned_restart_marker(&self.home, now, false, false)?
            }
            if self.checked {
                restart_loop_guard::record_notice_delivered(&self.home, now)?
            }
        } else if self.skip == Some(Skip::RestartLoop) {
            restart_notice::clear_planned_restart_marker(&self.home)?
        }
        self.settled = true;
        Ok(())
    }
}
