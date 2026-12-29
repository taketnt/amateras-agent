//! Transactional handover. The old worker stays current until the new worker acknowledges activation.
use super::accept::{ACK, CONNECTION, GO, LEND, LENT, READY};
use std::{
    io,
    time::{Duration, Instant},
};
const START: Duration = Duration::from_secs(4);
const TRANSFER: Duration = Duration::from_millis(1500);
const RETIRE: Duration = Duration::from_secs(2);
const INITIAL_DELAY: Duration = Duration::from_millis(250);
pub trait WorkerHost {
    type Worker;
    type Lease;
    type Connection;
    fn should_exit(&self) -> bool;
    fn spawn(&mut self) -> io::Result<Self::Worker>;
    fn pid(&self, worker: &Self::Worker) -> u32;
    fn alive(&self, worker: &Self::Worker) -> bool;
    fn handshake(&mut self, worker: &mut Self::Worker, timeout: Duration) -> io::Result<Vec<u8>>;
    fn take_or_bind_listener(&mut self) -> io::Result<Self::Lease>;
    fn close_initial(&mut self);
    fn lend(
        &mut self,
        worker: &mut Self::Worker,
        message: &[u8],
        timeout: Duration,
    ) -> io::Result<(Vec<u8>, Self::Lease)>;
    fn activate(
        &mut self,
        worker: &mut Self::Worker,
        message: &[u8],
        lease: Self::Lease,
    ) -> io::Result<()>;
    fn retire(&mut self, worker: Self::Worker, deadline: Duration);
    fn deliver(&mut self, connection: Self::Connection) -> io::Result<()>;
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WorkerId {
    pub pid: u32,
    pub generation: u64,
}
pub struct ListenerOwner<H: WorkerHost> {
    host: H,
    current: Option<(WorkerId, H::Worker)>,
    generation: u64,
    closed: bool,
    retry: Option<Instant>,
    delay: Duration,
}
fn changed() -> io::Error {
    io::Error::other("listener changed or shutting down")
}
impl<H: WorkerHost> ListenerOwner<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            current: None,
            generation: 0,
            closed: false,
            retry: None,
            delay: INITIAL_DELAY,
        }
    }
    pub fn worker(&self) -> Option<WorkerId> {
        self.current.as_ref().map(|(id, _)| *id)
    }
    pub fn pid(&self) -> Option<u32> {
        self.worker().map(|id| id.pid)
    }
    fn activate(&mut self, candidate: &mut H::Worker) -> io::Result<()> {
        if self.host.handshake(candidate, START)? != READY
            || !self.host.alive(candidate)
            || self.host.should_exit()
        {
            return Err(changed());
        }
        let listener = if let Some((_, previous)) = &mut self.current {
            let (tag, listener) = self.host.lend(previous, LEND, TRANSFER)?;
            if tag != LENT || !self.host.alive(previous) {
                return Err(changed());
            }
            listener
        } else {
            self.host.take_or_bind_listener()?
        };
        if self.host.should_exit() {
            return Err(changed());
        }
        self.host.activate(candidate, GO, listener)?;
        if self.host.handshake(candidate, TRANSFER)? != ACK
            || !self.host.alive(candidate)
            || self.host.should_exit()
        {
            return Err(changed());
        }
        Ok(())
    }
    pub fn replace(&mut self, expected_pid: Option<u32>) -> io::Result<u32> {
        if self.closed || self.host.should_exit() || self.pid() != expected_pid {
            return Err(changed());
        }
        let generation = self.generation.checked_add(1).ok_or_else(changed)?;
        let mut candidate = match self.host.spawn() {
            Ok(w) => w,
            Err(e) => {
                if self.current.is_none() {
                    self.host.close_initial()
                }
                return Err(e);
            }
        };
        let pid = self.host.pid(&candidate);
        let result = if pid == 0 || expected_pid == Some(pid) {
            Err(changed())
        } else {
            self.activate(&mut candidate)
        };
        if let Err(e) = result {
            self.host.retire(candidate, RETIRE);
            if self.current.is_none() {
                self.host.close_initial()
            }
            return Err(e);
        }
        self.generation = generation;
        self.retry = None;
        self.delay = INITIAL_DELAY;
        if let Some((_, old)) = self
            .current
            .replace((WorkerId { pid, generation }, candidate))
        {
            self.host.retire(old, RETIRE)
        }
        Ok(pid)
    }
    pub fn receive(&mut self, worker: WorkerId, tag: &[u8], conn: H::Connection) -> io::Result<()> {
        if self.closed
            || self.host.should_exit()
            || self.worker() != Some(worker)
            || tag != CONNECTION
        {
            return Err(changed());
        }
        self.host.deliver(conn)
    }
    pub fn lost(&mut self, worker: WorkerId, now: Instant) {
        if self.closed || self.worker() != Some(worker) {
            return;
        }
        if let Some((_, old)) = self.current.take() {
            self.host.retire(old, RETIRE)
        }
        if !self.host.should_exit() {
            self.retry = now.checked_add(self.delay)
        }
    }
    pub fn recovery_deadline(&self) -> Option<Instant> {
        self.retry
    }
    pub fn recover(&mut self, now: Instant) -> io::Result<Option<u32>> {
        if self.closed
            || self.host.should_exit()
            || self.current.is_some()
            || self.retry.is_none_or(|t| t > now)
        {
            return Ok(None);
        }
        match self.replace(None) {
            Ok(pid) => Ok(Some(pid)),
            Err(e) => {
                self.delay = (self.delay * 2).min(Duration::from_secs(5));
                self.retry = now.checked_add(self.delay);
                Err(e)
            }
        }
    }
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.retry = None;
        self.host.close_initial();
        if let Some((_, w)) = self.current.take() {
            self.host.retire(w, RETIRE)
        }
    }
}
impl<H: WorkerHost> Drop for ListenerOwner<H> {
    fn drop(&mut self) {
        self.close()
    }
}
