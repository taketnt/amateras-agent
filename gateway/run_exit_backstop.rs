//! Teardown watchdog. The runtime supplies signal notifications and exit callbacks.
use std::{
    io,
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};
pub const POST_TEARDOWN_EXIT_GRACE_S: u64 = 10;
pub const POST_TEARDOWN_CLEANUP_TIMEOUT_S: u64 = 2;
pub struct ExitBackstop {
    pub grace: Duration,
    pub cleanup_timeout: Duration,
    pub loop_closed: Box<dyn FnOnce() -> bool + Send>,
    pub cleanup: Box<dyn FnOnce(i32) + Send>,
    pub fallback: Box<dyn FnOnce(i32) + Send>,
}
impl ExitBackstop {
    pub fn arm_post_teardown_exit(self, code: i32) -> io::Result<Sender<()>> {
        let (signal, rx) = mpsc::channel();
        let hold = signal.clone();
        thread::Builder::new()
            .name("gateway-post-teardown-exit".into())
            .spawn(move || {
                let _ = rx.recv_timeout(self.grace);
                drop(hold);
                if (self.loop_closed)() {
                    return;
                }
                let (done, wait) = mpsc::channel();
                let cleanup = self.cleanup;
                let worker = thread::Builder::new()
                    .name("gateway-post-teardown-cleanup".into())
                    .spawn(move || {
                        cleanup(code);
                        let _ = done.send(());
                    });
                if worker.is_err() || wait.recv_timeout(self.cleanup_timeout).is_err() {
                    (self.fallback)(code);
                }
            })?;
        Ok(signal)
    }
    pub fn exit_after_teardown<E>(
        self,
        start: impl FnOnce() -> Result<bool, E>,
        error_code: impl FnOnce(&E) -> i32,
    ) -> (Result<bool, E>, io::Result<Sender<()>>) {
        let result = start();
        let code = match &result {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(e) => error_code(e),
        };
        (result, self.arm_post_teardown_exit(code))
    }
}
