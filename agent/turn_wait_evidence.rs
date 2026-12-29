//! Context is passed explicitly so concurrent turns cannot acquire each other's evidence.
use std::time::{SystemTime, UNIX_EPOCH};

pub trait WaitBinding<A> {
    type Error;
    fn owns(&self, agent: &A) -> Result<bool, Self::Error>;
    fn record(&self, now: f64, deadline: f64) -> Result<(), Self::Error>;
    fn clear(&self) -> Result<(), Self::Error>;
}

#[must_use]
pub struct AdmissionWait<'a, A, B: WaitBinding<A>> {
    binding: &'a B,
    marker: std::marker::PhantomData<fn(&A)>,
}
impl<A, B: WaitBinding<A>> Drop for AdmissionWait<'_, A, B> {
    fn drop(&mut self) {
        let _ = self.binding.clear();
    }
}
pub fn wait_started<'a, A, B: WaitBinding<A>>(
    binding: Option<&'a B>,
    agent: &A,
    remaining_s: f64,
) -> Option<AdmissionWait<'a, A, B>> {
    let binding = binding?;
    if !binding.owns(agent).ok()? {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    binding.record(now, now + remaining_s.max(0.)).ok()?;
    Some(AdmissionWait {
        binding,
        marker: std::marker::PhantomData,
    })
}
pub fn wait_cleared<A, B: WaitBinding<A>>(binding: AdmissionWait<'_, A, B>) {
    drop(binding);
}
