//! A nested silence guard belongs to its originating thread.
use std::{cell::Cell, marker::PhantomData, rc::Rc};
thread_local! {static DEPTH:Cell<usize>=const{Cell::new(0)};}
#[must_use]
pub struct Silence(PhantomData<Rc<()>>);
pub fn silence() -> Silence {
    DEPTH.with(|d| d.set(d.get() + 1));
    Silence(PhantomData)
}
pub fn silenced() -> bool {
    DEPTH.with(|d| d.get() > 0)
}
impl Drop for Silence {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get() - 1))
    }
}
