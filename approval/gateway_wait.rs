//! One outstanding human decision per serial Gateway worker.
use super::gate::Choice;
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

pub(crate) struct Pending {
    deadline: Instant,
    tx: SyncSender<Choice>,
}

impl Pending {
    pub fn start(timeout: Duration) -> (Self, Receiver<Choice>) {
        let (tx, rx) = mpsc::sync_channel(1);
        (
            Self {
                deadline: Instant::now() + timeout,
                tx,
            },
            rx,
        )
    }
    pub fn resolve(self, choice: Choice) -> bool {
        Instant::now() < self.deadline && self.tx.try_send(choice).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_or_disconnected_never_accepts() {
        let (p, rx) = Pending::start(Duration::ZERO);
        assert!(!p.resolve(Choice::Once));
        assert!(rx.try_recv().is_err());
        let (p, rx) = Pending::start(Duration::from_secs(1));
        drop(rx);
        assert!(!p.resolve(Choice::Always));
    }
}
