//! One authorized, host-owned connection per forward. The application never
//! receives credentials, shell commands or raw child diagnostics.
use std::{net::IpAddr, time::Duration};

const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_DELAY: Duration = Duration::from_millis(100);
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Forward {
    pub local_port: u16,
    pub remote_port: u16,
    pub remote_host: IpAddr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Denied,
    PortInUse,
    Timeout,
    Unreachable,
    CleanupFailed,
}

pub trait Host {
    type Child;
    /// The adapter is permanently bound to the user's configured gateway.
    fn probe_authorized_gateway(&mut self, timeout: Duration) -> Result<(), Error>;
    fn allowed(&self, spec: Forward) -> bool;
    fn local_port_busy(&self, port: u16, timeout: Duration) -> bool;
    /// Bind only to loopback. No shell, control socket or agent forwarding.
    fn start(&mut self, spec: Forward) -> Result<Self::Child, Error>;
    fn running(&self, child: &Self::Child) -> bool;
    fn owns_ready_listener(&self, child: &Self::Child, port: u16, timeout: Duration) -> bool;
    fn now(&self) -> Duration;
    fn sleep(&self, duration: Duration);
    fn terminate(&self, child: &Self::Child);
    fn wait(&self, child: &Self::Child, timeout: Duration) -> bool;
    fn kill(&self, child: &Self::Child);
}

pub struct NoMuxSshConnection<H: Host> {
    host: H,
    children: Vec<(Forward, H::Child)>,
    opened: bool,
    connect_timeout: Duration,
    forward_timeout: Duration,
}

impl<H: Host> NoMuxSshConnection<H> {
    pub const REQUIRES_CONTROL_PATH: bool = false;

    pub fn new(host: H, connect_timeout: Duration, forward_timeout: Duration) -> Self {
        Self {
            host,
            children: Vec::new(),
            opened: false,
            connect_timeout,
            forward_timeout,
        }
    }

    pub fn open(&mut self) -> Result<(), Error> {
        self.opened = false;
        self.host.probe_authorized_gateway(self.connect_timeout)?;
        self.opened = true;
        Ok(())
    }

    pub fn is_alive(&mut self) -> bool {
        if self.children.is_empty() {
            self.host
                .probe_authorized_gateway(self.connect_timeout)
                .is_ok()
        } else {
            self.children
                .iter()
                .all(|(_, child)| self.host.running(child))
        }
    }

    pub fn forward(&mut self, spec: Forward) -> Result<(), Error> {
        if !self.opened
            || spec.local_port == 0
            || spec.remote_port == 0
            || !spec.remote_host.is_loopback()
            || !self.host.allowed(spec)
        {
            return Err(Error::Denied);
        }
        if self
            .children
            .iter()
            .any(|(f, _)| f.local_port == spec.local_port)
            || self.host.local_port_busy(spec.local_port, PROBE_TIMEOUT)
        {
            return Err(Error::PortInUse);
        }
        let child = self.host.start(spec)?;
        self.children.push((spec, child));
        let child = &self.children.last().unwrap().1;
        let deadline = self.host.now().saturating_add(self.forward_timeout);
        while self.host.running(child) && self.host.now() < deadline {
            if self
                .host
                .owns_ready_listener(child, spec.local_port, PROBE_TIMEOUT)
                && self.host.running(child)
            {
                return Ok(());
            }
            self.host.sleep(POLL_DELAY);
        }
        let error = if self.host.running(child) {
            Error::Timeout
        } else {
            Error::Unreachable
        };
        self.cancel_forward(spec)?;
        Err(error)
    }

    fn stop(&mut self, index: usize) -> Result<(), Error> {
        let child = &self.children[index].1;
        if self.host.running(child) {
            self.host.terminate(child);
            if !self.host.wait(child, STOP_TIMEOUT) {
                self.host.kill(child);
                if !self.host.wait(child, STOP_TIMEOUT) {
                    return Err(Error::CleanupFailed);
                }
            }
        }
        self.children.remove(index);
        Ok(())
    }

    pub fn cancel_forward(&mut self, spec: Forward) -> Result<(), Error> {
        if let Some(index) = self.children.iter().position(|(f, _)| *f == spec) {
            self.stop(index)?;
        }
        Ok(())
    }

    pub fn close(&mut self) -> Result<(), Error> {
        self.opened = false;
        let mut outcome = Ok(());
        for index in (0..self.children.len()).rev() {
            if self.stop(index).is_err() {
                outcome = Err(Error::CleanupFailed);
            }
        }
        outcome
    }
}

impl<H: Host> Drop for NoMuxSshConnection<H> {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct Local {
        killed: Cell<bool>,
        elapsed: Cell<Duration>,
    }

    impl Host for Local {
        type Child = ();
        fn probe_authorized_gateway(&mut self, _: Duration) -> Result<(), Error> {
            Ok(())
        }
        fn allowed(&self, _: Forward) -> bool {
            true
        }
        fn local_port_busy(&self, _: u16, _: Duration) -> bool {
            false
        }
        fn start(&mut self, _: Forward) -> Result<(), Error> {
            Ok(())
        }
        fn running(&self, _: &()) -> bool {
            !self.killed.get()
        }
        fn owns_ready_listener(&self, _: &(), _: u16, _: Duration) -> bool {
            false
        }
        fn now(&self) -> Duration {
            self.elapsed.get()
        }
        fn sleep(&self, duration: Duration) {
            self.elapsed.set(self.elapsed.get() + duration);
        }
        fn terminate(&self, _: &()) {}
        fn wait(&self, _: &(), _: Duration) -> bool {
            self.killed.get()
        }
        fn kill(&self, _: &()) {
            self.killed.set(true);
        }
    }

    #[test]
    fn timeout_cleans_up_and_repeated_cancel_is_safe() {
        let mut connection = NoMuxSshConnection::new(Local::default(), STOP_TIMEOUT, POLL_DELAY);
        let spec = Forward {
            local_port: 1234,
            remote_port: 5678,
            remote_host: "127.0.0.1".parse().unwrap(),
        };
        assert_eq!(connection.forward(spec), Err(Error::Denied));
        connection.open().unwrap();
        assert_eq!(connection.forward(spec), Err(Error::Timeout));
        assert!(connection.host.killed.get());
        assert!(connection.children.is_empty());
        connection.cancel_forward(spec).unwrap();
    }
}
