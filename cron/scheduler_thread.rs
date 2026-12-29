//! Restart a failed ticker only when no shutdown was requested.
use std::{
    io,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub struct SupervisedTickerThread {
    target: Arc<dyn Fn() + Send + Sync>,
    stop: Arc<AtomicBool>,
    crashed: Arc<AtomicBool>,
    name: String,
    handle: Option<JoinHandle<()>>,
    started: bool,
    pub restarts: usize,
}

impl SupervisedTickerThread {
    pub fn new(
        target: impl Fn() + Send + Sync + 'static,
        stop: Arc<AtomicBool>,
        name: &str,
    ) -> Self {
        Self {
            target: Arc::new(target),
            stop,
            crashed: Arc::new(AtomicBool::new(false)),
            name: name.into(),
            handle: None,
            started: false,
            restarts: 0,
        }
    }

    fn spawn(&mut self) -> io::Result<()> {
        let target = self.target.clone();
        let crashed = self.crashed.clone();
        self.handle = Some(
            thread::Builder::new()
                .name(self.name.clone())
                .spawn(move || {
                    crashed.store(false, Ordering::Release);
                    if let Err(cause) = catch_unwind(AssertUnwindSafe(|| target())) {
                        crashed.store(true, Ordering::Release);
                        std::panic::resume_unwind(cause);
                    }
                })?,
        );
        self.started = true;
        Ok(())
    }

    pub fn start(&mut self) -> io::Result<()> {
        if self.started {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "ticker already started",
            ));
        }
        self.spawn()
    }

    pub fn is_alive(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }

    pub fn join(&mut self, timeout: Option<Duration>) -> bool {
        if let Some(limit) = timeout {
            let start = Instant::now();
            while self.is_alive() {
                let left = limit.saturating_sub(start.elapsed());
                if left.is_zero() {
                    return false;
                }
                thread::sleep(left.min(Duration::from_millis(5)));
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        true
    }

    pub fn restart_if_dead(&mut self) -> io::Result<bool> {
        if self.stop.load(Ordering::Acquire)
            || self.is_alive()
            || !self.crashed.load(Ordering::Acquire)
        {
            return Ok(false);
        }
        self.join(None);
        self.spawn()?;
        self.restarts += 1;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_unexpected_failure_restarts() {
        let fail = AtomicBool::new(true);
        let mut ticker = SupervisedTickerThread::new(
            move || assert!(!fail.swap(false, Ordering::Relaxed)),
            Arc::new(AtomicBool::new(false)),
            "ticker-test",
        );
        ticker.start().unwrap();
        ticker.join(None);
        assert!(ticker.restart_if_dead().unwrap());
        ticker.join(None);
        assert!(!ticker.restart_if_dead().unwrap());
        assert_eq!(ticker.restarts, 1);
    }
}
