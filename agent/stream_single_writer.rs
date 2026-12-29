use std::sync::atomic::{AtomicU64, Ordering};
#[derive(Default)]
pub struct StreamWriters(AtomicU64);
impl StreamWriters {
    pub fn claim_stream_writer(&self) -> u64 {
        let mut old = self.0.load(Ordering::Acquire);
        loop {
            let next = old.wrapping_add(1).max(1);
            match self
                .0
                .compare_exchange_weak(old, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return next,
                Err(current) => old = current,
            }
        }
    }
    pub fn stream_writer_is_current(&self, token: u64) -> bool {
        token == 0 || self.0.load(Ordering::Acquire) == token
    }
    pub fn stream_writer_superseded(&self, token: u64) -> bool {
        !self.stream_writer_is_current(token)
    }
}
