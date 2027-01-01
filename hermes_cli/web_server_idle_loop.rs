//! A one-second maintenance tick with an interruptible exit wait.
use std::{
    sync::{Condvar, Mutex},
    time::Duration,
};

#[derive(Default)]
pub struct IdleServer {
    exit: Mutex<bool>,
    wake: Condvar,
}

impl IdleServer {
    pub fn should_exit(&self) -> bool {
        *self.exit.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Call from normal thread context, including a host's signal dispatcher.
    pub fn set_should_exit(&self, exit: bool) {
        *self.exit.lock().unwrap_or_else(|e| e.into_inner()) = exit;
        if exit {
            self.wake.notify_all();
        }
    }

    pub fn wait_for_exit(&self, timeout: Duration) -> bool {
        let guard = self.exit.lock().unwrap_or_else(|e| e.into_inner());
        let (exit, _) = self
            .wake
            .wait_timeout_while(guard, timeout, |exit| !*exit)
            .unwrap_or_else(|e| e.into_inner());
        *exit
    }

    pub fn main_loop(&self, mut on_tick: impl FnMut(u64) -> bool) {
        while !self.should_exit() && !on_tick(0) {
            if self.wait_for_exit(Duration::from_secs(1)) {
                break;
            }
        }
    }
}

/// Preserve the host's own loop for nonstandard servers and Windows.
pub fn quiet_when_idle(stock_server: bool) -> Option<IdleServer> {
    (stock_server && !cfg!(windows)).then(IdleServer::default)
}

pub const TICK_S: f64 = 1.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exit_requested_inside_the_tick_is_not_lost() {
        let server = IdleServer::default();
        let mut calls = 0;
        server.main_loop(|counter| {
            assert_eq!(counter, 0);
            calls += 1;
            server.set_should_exit(true);
            false
        });
        assert_eq!(calls, 1);
        assert!(server.wait_for_exit(Duration::ZERO));
        assert!(quiet_when_idle(false).is_none());
    }
}
