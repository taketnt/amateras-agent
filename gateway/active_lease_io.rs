//! Release active-session slots in FIFO order off the owner loop.
use std::{io, sync::mpsc, thread};
pub trait ActiveLease: Send + 'static {
    fn mark_release_queued(&mut self);
    fn release(self);
}
pub struct Releases<L> {
    queue: mpsc::Sender<L>,
}
impl<L: ActiveLease> Releases<L> {
    pub fn start() -> io::Result<Self> {
        let (queue, rx) = mpsc::channel::<L>();
        thread::Builder::new()
            .name("active-lease-io".into())
            .spawn(move || {
                for lease in rx {
                    let _ =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lease.release()));
                }
            })?;
        Ok(Self { queue })
    }
    pub fn release_soon(&self, mut lease: L) -> Result<(), L> {
        lease.mark_release_queued();
        self.queue.send(lease).map_err(|e| e.0)
    }
}
