use std::sync::atomic::{AtomicU64,Ordering};
#[derive(Default)]
pub struct StreamWriters(AtomicU64);
impl StreamWriters{
pub fn claim_stream_writer(&self)->u64{
let old=self.0.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|Some(n.wrapping_add(1).max(1))).unwrap();
old.wrapping_add(1).max(1)
}
pub fn stream_writer_is_current(&self,token:u64)->bool{token==0||self.0.load(Ordering::Acquire)==token}
pub fn stream_writer_superseded(&self,token:u64)->bool{!self.stream_writer_is_current(token)}
}