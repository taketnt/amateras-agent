//! Keeps a room driver lease alive while a turn waits for its profile lock and
//! runs. A renewal that finds the lease lost stops the keeper, and `renew_now`
//! fences the turn before submit.

use std::{
    fmt::Display,
    sync::{
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

struct State<L, E> {
    lease: L,
    lost: Option<E>,
}

type Renew<L, E> = dyn Fn(&L) -> Result<L, E> + Send + Sync;

/// Renews the lease every `interval` until dropped.
pub struct LeaseKeeper<L, E> {
    state: Arc<Mutex<State<L, E>>>,
    renew: Arc<Renew<L, E>>,
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Renews under the state lock, so the two renewing threads cannot interleave.
fn renew_once<L, E: Clone>(state: &mut State<L, E>, renew: &Renew<L, E>) -> Result<(), E> {
    if let Some(error) = &state.lost {
        return Err(error.clone());
    }
    state.lease = renew(&state.lease)?;
    Ok(())
}

impl<L, E> LeaseKeeper<L, E>
where
    L: Clone + Send + 'static,
    E: Clone + Display + Send + 'static,
{
    /// `is_lost` marks errors after which the lease cannot be renewed (stale or
    /// room unavailable); other errors are retried on the next tick.
    pub fn start(
        lease: L,
        renew: impl Fn(&L) -> Result<L, E> + Send + Sync + 'static,
        is_lost: impl Fn(&E) -> bool + Send + 'static,
        interval: Duration,
    ) -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(State { lease, lost: None }));
        let renew: Arc<Renew<L, E>> = Arc::new(renew);
        let (stop, stopped) = mpsc::channel::<()>();
        let (shared, renewing) = (state.clone(), renew.clone());
        let thread = thread::Builder::new()
            .name("hosted-room-lease".into())
            .spawn(move || {
                while stopped.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
                    let mut state = lock(&shared);
                    match renew_once(&mut state, renewing.as_ref()) {
                        Ok(()) => {}
                        Err(error) if is_lost(&error) => {
                            state.lost = Some(error);
                            return;
                        }
                        Err(error) => eprintln!("room lease renewal failed: {error}"),
                    }
                }
            })?;
        Ok(Self {
            state,
            renew,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn lease(&self) -> L {
        lock(&self.state).lease.clone()
    }

    /// Renews on the caller's thread; fails if the lease was lost during the wait.
    pub fn renew_now(&self) -> Result<(), E> {
        renew_once(&mut lock(&self.state), self.renew.as_ref())
    }
}

impl<L, E> Drop for LeaseKeeper<L, E> {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
