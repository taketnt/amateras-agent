//! Inbound drain only. Outbound Web API clients remain owned by the gateway.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

pub trait Watchdog: Send {
    fn is_finished(&self) -> bool;
    /// Signal cancellation and wait for termination before returning.
    fn cancel_and_wait(self: Box<Self>);
}

pub struct SlackSocketLifecycle<T> {
    running: AtomicBool,
    watchdog: Mutex<Option<Box<dyn Watchdog>>>,
    socket: Mutex<T>,
}

impl<T> SlackSocketLifecycle<T> {
    pub fn new(socket: T, watchdog: Option<Box<dyn Watchdog>>) -> Self {
        Self {
            running: AtomicBool::new(true),
            watchdog: Mutex::new(watchdog),
            socket: Mutex::new(socket),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// All reconnect paths, including completion callbacks, must use this gate.
    pub fn reconnect<R>(&self, restart: impl FnOnce(&mut T) -> R) -> Option<R> {
        if !self.is_running() {
            return None;
        }
        let mut socket = self.socket.lock().ok()?;
        self.is_running().then(|| restart(&mut socket))
    }

    pub fn cancel_socket_watchdog(&self) {
        let task = self
            .watchdog
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(task) = task.filter(|t| !t.is_finished()) {
            task.cancel_and_wait();
        }
    }

    pub fn stop_inbound<R>(&self, stop: impl FnOnce(&mut T) -> R) -> R {
        self.running.store(false, Ordering::Release);
        self.cancel_socket_watchdog();
        let mut socket = self.socket.lock().unwrap_or_else(|p| p.into_inner());
        stop(&mut socket)
    }
}
