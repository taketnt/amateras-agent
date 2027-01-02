//! One successfully initialized instance per slot. Failed construction can be retried.
use std::sync::{Arc, Mutex};
pub struct SingletonSlot<T>(Mutex<Option<Arc<T>>>);
impl<T> Default for SingletonSlot<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}
impl<T> SingletonSlot<T> {
    pub fn get<E>(&self, build: impl FnOnce() -> Result<T, E>) -> Result<Arc<T>, E> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(value) = slot.as_ref() {
            return Ok(value.clone());
        }
        let value = Arc::new(build()?);
        *slot = Some(value.clone());
        Ok(value)
    }
    pub fn peek(&self) -> Option<Arc<T>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn reset(&self) {
        let previous = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(previous)
    }
}
pub struct LazySingleton<T, F> {
    slot: SingletonSlot<T>,
    factory: F,
}
pub fn lazy_singleton<T, E, F: Fn() -> Result<T, E>>(factory: F) -> LazySingleton<T, F> {
    LazySingleton {
        slot: SingletonSlot::default(),
        factory,
    }
}
impl<T, E, F: Fn() -> Result<T, E>> LazySingleton<T, F> {
    pub fn get(&self) -> Result<Arc<T>, E> {
        self.slot.get(&self.factory)
    }
    pub fn reset(&self) {
        self.slot.reset()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn first_success_wins_and_failures_retry() {
        let slot = SingletonSlot::default();
        assert!(slot.peek().is_none());
        assert!(slot.get(|| Err::<u8, _>("down")).is_err());
        assert!(slot.peek().is_none());
        assert_eq!(*slot.get(|| Ok::<_, ()>(1)).unwrap(), 1);
        assert_eq!(*slot.get(|| Ok::<_, ()>(2)).unwrap(), 1);
        slot.reset();
        assert_eq!(*slot.get(|| Ok::<_, ()>(3)).unwrap(), 3);
        let calls = Cell::new(0);
        let lazy = lazy_singleton(|| {
            calls.set(calls.get() + 1);
            Ok::<_, ()>(calls.get())
        });
        assert_eq!((*lazy.get().unwrap(), *lazy.get().unwrap()), (1, 1));
        lazy.reset();
        assert_eq!(*lazy.get().unwrap(), 2);
    }
}
