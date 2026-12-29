//! Wake the durable delivery drain on changes to a profile queue or its WAL.
use crate::cron::delivery_queue::queue_path;
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

pub const DELIVERY_QUEUE_WATCH_SECONDS: f64 = 1.;
pub const DRAIN_LABEL: &str = "Cron durable delivery queue drain";

type Stamp = Vec<(PathBuf, SystemTime, u64)>;
pub struct DeliveryQueueWatch {
    files: Vec<PathBuf>,
    seen: Stamp,
}
impl DeliveryQueueWatch {
    pub fn new(homes: &[PathBuf]) -> Self {
        let mut watch = Self {
            files: vec![],
            seen: vec![],
        };
        watch.refresh_homes(homes);
        watch.seen = watch.stamp();
        watch
    }
    pub fn refresh_homes(&mut self, homes: &[PathBuf]) {
        self.files = homes
            .iter()
            .flat_map(|home| {
                let db = queue_path(home);
                let mut wal = db.as_os_str().to_owned();
                wal.push("-wal");
                [db, PathBuf::from(wal)]
            })
            .collect();
    }
    fn stamp(&self) -> Stamp {
        self.files
            .iter()
            .filter_map(|p| {
                let meta = p.metadata().ok()?;
                Some((p.clone(), meta.modified().ok()?, meta.len()))
            })
            .collect()
    }
    pub fn changed(&mut self) -> bool {
        let current = self.stamp();
        if self.seen == current {
            return false;
        }
        self.seen = current;
        true
    }
}
/// The wait callback returns true when stopped. Queue delivery requires a host callback.
pub fn wait_for_next_tick(
    interval: Duration,
    watch: Option<&mut DeliveryQueueWatch>,
    homes: &[PathBuf],
    mut wait: impl FnMut(Duration) -> bool,
    mut chore: impl FnMut(&str),
) {
    let Some(w) = watch else {
        wait(interval);
        return;
    };
    w.refresh_homes(homes);
    let start = Instant::now();
    loop {
        let remaining = interval.saturating_sub(start.elapsed());
        if wait(remaining.min(Duration::from_secs_f64(DELIVERY_QUEUE_WATCH_SECONDS))) {
            return;
        }
        if w.changed() {
            chore(DRAIN_LABEL);
        }
        if start.elapsed() >= interval {
            return;
        }
    }
}
