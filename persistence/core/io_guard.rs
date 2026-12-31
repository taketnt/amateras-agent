//! Detect storage calls made while a tracked in-process lock is held.
use std::{
    cell::RefCell,
    collections::HashSet,
    ops::{Deref, DerefMut},
    panic::Location,
    sync::{LazyLock, Mutex, MutexGuard, RwLock, TryLockError},
};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    Warn,
    Raise,
}
static MODE: RwLock<Mode> = RwLock::new(Mode::Warn);
static WARNED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
thread_local! {static HELD:RefCell<Vec<(usize,String)>>=const{RefCell::new(Vec::new())};}
pub fn set_mode(mode: Mode) -> Mode {
    std::mem::replace(&mut *MODE.write().unwrap_or_else(|p| p.into_inner()), mode)
}
pub struct MemoryLock<T> {
    name: String,
    inner: Mutex<T>,
}
pub struct Guard<'a, T> {
    id: usize,
    guard: MutexGuard<'a, T>,
}
impl<T> MemoryLock<T> {
    pub fn new(name: impl Into<String>, value: T) -> Self {
        Self {
            name: name.into(),
            inner: Mutex::new(value),
        }
    }
    #[track_caller]
    pub fn acquire(&self) -> Guard<'_, T> {
        self.track(self.inner.lock().unwrap_or_else(|p| p.into_inner()))
    }
    #[track_caller]
    pub fn try_acquire(&self) -> Option<Guard<'_, T>> {
        match self.inner.try_lock() {
            Ok(g) => Some(self.track(g)),
            Err(TryLockError::Poisoned(p)) => Some(self.track(p.into_inner())),
            Err(TryLockError::WouldBlock) => None,
        }
    }
    #[track_caller]
    fn track<'a>(&self, guard: MutexGuard<'a, T>) -> Guard<'a, T> {
        let at = Location::caller();
        let id = std::ptr::from_ref(self) as usize;
        HELD.with_borrow_mut(|entries| {
            entries.push((id, format!("{} {}:{}", self.name, at.file(), at.line())))
        });
        Guard { id, guard }
    }
}
impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.guard
    }
}
impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}
impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        let _ = HELD.try_with(|cell| {
            let mut entries = cell.borrow_mut();
            if let Some(i) = entries.iter().rposition(|(id, _)| *id == self.id) {
                entries.remove(i);
            }
        });
    }
}
pub fn held_sections() -> Vec<String> {
    HELD.with_borrow(|entries| entries.iter().map(|(_, name)| name.clone()).collect())
}
pub fn check_storage_io(operation: &str) -> Result<(), String> {
    if HELD.with_borrow(Vec::is_empty) {
        return Ok(());
    }
    let mode = *MODE.read().unwrap_or_else(|p| p.into_inner());
    if mode == Mode::Off {
        return Ok(());
    }
    let sections = held_sections();
    let message = format!(
        "storage {operation} while holding in-memory lock(s): {}",
        sections.join("; ")
    );
    if mode == Mode::Raise {
        return Err(message);
    }
    let fresh = {
        let mut warned = WARNED.lock().unwrap_or_else(|p| p.into_inner());
        let count = warned.len();
        warned.extend(sections);
        count != warned.len()
    };
    if fresh {
        eprintln!("{message}")
    }
    Ok(())
}
crate::native::failure::named! {
    StorageIOUnderMemoryLock: ["RuntimeError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guards_track_only_current_thread_and_release_out_of_order() {
        let a = MemoryLock::new("first", 1);
        let b = MemoryLock::new("second", 2);
        let x = a.acquire();
        let mut y = b.acquire();
        assert!(b.try_acquire().is_none());
        assert_eq!(held_sections().len(), 2);
        drop(x);
        *y += 1;
        assert_eq!(
            std::thread::spawn(held_sections).join().unwrap(),
            Vec::<String>::new()
        );
        let old = set_mode(Mode::Raise);
        let err = crate::persistence::sqlite::conversation::sessions::connect(
            std::path::Path::new(""),
            false,
        )
        .err();
        set_mode(old);
        assert!(err.unwrap().contains("second"));
        drop(y);
        assert!(held_sections().is_empty());
        assert_eq!(*b.acquire(), 3);
    }
}
