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

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    struct Probe<'a>(&'a std::cell::Cell<usize>);
    impl Selector for Probe<'_> {
        fn wait_readable(&mut self, timeout: Duration) -> io::Result<bool> {
            Ok(timeout == Duration::ZERO)
        }
        fn close(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }
    #[test]
    fn fallback_and_close() {
        let closed = std::cell::Cell::new(0);
        let mut calls = Vec::new();
        let mut waiter = open_fd_waiter(2048, false, |fd, poll| {
            calls.push((fd, poll));
            if poll {
                Ok(Probe(&closed))
            } else {
                Err(io::ErrorKind::Unsupported.into())
            }
        })
        .unwrap()
        .unwrap();
        assert_eq!(calls, [(2048, false), (2048, true)]);
        assert!(waiter.wait(-1.).unwrap());
        assert!(!waiter.wait(1.).unwrap());
        waiter.close();
        assert!(waiter.wait(0.).is_err());
        drop(waiter);
        assert_eq!(closed.get(), 1);
        assert!(open_fd_waiter::<Probe>(9, true, |_, poll| {
            assert!(!poll);
            Err(io::ErrorKind::Unsupported.into())
        })
        .is_err());
        assert!(open_fd_waiter::<Probe>(9, false, |_, poll| {
            assert!(!poll);
            Err(io::Error::from_raw_os_error(9))
        })
        .unwrap()
        .is_none());
    }
}
