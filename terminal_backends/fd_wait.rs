//! The host provides platform readiness without exposing raw descriptor operations.
use std::{io, time::Duration};
pub trait Selector {
    fn wait_readable(&mut self, timeout: Duration) -> io::Result<bool>;
    fn close(&mut self);
}
pub struct FdWaiter<S: Selector> {
    selector: Option<S>,
}
impl<S: Selector> FdWaiter<S> {
    pub fn wait(&mut self, timeout_s: f64) -> io::Result<bool> {
        if !timeout_s.is_finite() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let timeout = Duration::try_from_secs_f64(timeout_s.max(0.0))
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        self.selector
            .as_mut()
            .ok_or(io::ErrorKind::NotConnected)?
            .wait_readable(timeout)
    }
    pub fn close(&mut self) {
        if let Some(mut s) = self.selector.take() {
            s.close();
        }
    }
}
impl<S: Selector> Drop for FdWaiter<S> {
    fn drop(&mut self) {
        self.close();
    }
}
pub fn open_fd_waiter<S: Selector>(
    fd: i32,
    darwin_char_device: bool,
    mut register: impl FnMut(i32, bool) -> io::Result<S>,
) -> io::Result<Option<FdWaiter<S>>> {
    if fd < 0 {
        return Ok(None);
    }
    let selector = match register(fd, false) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::InvalidInput || e.raw_os_error() == Some(9) => {
            return Ok(None)
        }
        Err(e) if darwin_char_device => return Err(e),
        Err(_) => register(fd, true)?,
    };
    Ok(Some(FdWaiter {
        selector: Some(selector),
    }))
}
