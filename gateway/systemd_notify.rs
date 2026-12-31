//! Local systemd notifications. A worker thread must never acknowledge a stalled event loop.
fn address() -> Option<String> {
    std::env::var("NOTIFY_SOCKET")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|s| cfg!(unix) && !s.is_empty())
}
#[cfg(unix)]
fn send(addr: &str, msg: &str) -> std::io::Result<usize> {
    let socket = std::os::unix::net::UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    #[cfg(target_os = "linux")]
    if let Some(name) = addr.strip_prefix('@') {
        use std::os::{linux::net::SocketAddrExt, unix::net::SocketAddr};
        socket.connect_addr(&SocketAddr::from_abstract_name(name.as_bytes())?)?;
        return socket.send(msg.as_bytes());
    }
    if !addr.starts_with('/') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid notify socket",
        ));
    }
    socket.connect(addr)?;
    socket.send(msg.as_bytes())
}
pub fn notify(message: &str) -> bool {
    #[cfg(unix)]
    {
        !message.is_empty()
            && address().is_some_and(|v| send(&v, message).is_ok_and(|n| n == message.len()))
    }
    #[cfg(not(unix))]
    {
        let _ = message;
        false
    }
}
pub fn extend_start_timeout(seconds: f64) -> bool {
    let micros = seconds * 1e6;
    micros.is_finite()
        && micros > 0.0
        && micros < u64::MAX as f64
        && notify(&format!("EXTEND_TIMEOUT_USEC={}", micros as u64))
}
pub fn watchdog_interval_seconds() -> Option<f64> {
    address()?;
    let secs = std::env::var("WATCHDOG_USEC")
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?
        / 1e6;
    (secs.is_finite() && secs > 0.0).then_some(secs)
}
pub struct SystemdWatchdog {
    cadence: f64,
    tolerance: f64,
    next: Option<f64>,
    unhealthy: bool,
    stopped: bool,
}
impl SystemdWatchdog {
    pub fn configured(enabled: bool, tolerance: Option<f64>) -> Option<Self> {
        let interval = watchdog_interval_seconds()?;
        enabled.then_some(Self {
            cadence: (interval / 2.0).max(0.01),
            tolerance: tolerance
                .filter(|v| v.is_finite())
                .unwrap_or((interval / 4.0).max(0.1))
                .max(0.0),
            next: None,
            unhealthy: false,
            stopped: false,
        })
    }
    pub fn start(&mut self, now: f64) -> bool {
        if !now.is_finite() {
            return false;
        }
        if self.next.is_none() {
            self.stopped = false;
            self.unhealthy = false;
            self.next = Some(now + self.cadence)
        }
        true
    }
    pub fn ready(&self, status: &str) -> bool {
        let status = if status.is_empty() {
            "Gateway running"
        } else {
            status
        };
        notify(&format!(
            "READY=1\nSTATUS={}",
            status.replace(['\n', '\r'], " ")
        ))
    }
    pub fn deadline(&self) -> Option<f64> {
        self.next
    }
    pub fn unhealthy(&self) -> bool {
        self.unhealthy
    }
    pub fn record_tick(&mut self, now: f64) -> bool {
        let Some(scheduled) = self.next else {
            return false;
        };
        if self.stopped || self.unhealthy || now < scheduled {
            return false;
        }
        let lag = now - scheduled;
        if !lag.is_finite() || lag > self.tolerance {
            self.unhealthy = true;
            self.next = None;
            notify("STATUS=watchdog unhealthy: event loop progress is late");
            return false;
        }
        notify("WATCHDOG=1");
        let next = scheduled + self.cadence;
        self.next = Some(if next < now { now + self.cadence } else { next });
        true
    }
    pub fn stop(&mut self) {
        self.next = None;
        if !self.stopped {
            self.stopped = true;
            notify("STOPPING=1");
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("NOTIFY_SOCKET", InputType::Text, None),
        Input::new("WATCHDOG_USEC", InputType::Text, None),
    ]
};
