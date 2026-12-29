//! Offload work and wait only for siblings of the same chat active at completion.
use std::{
    collections::HashMap,
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
};

#[derive(Default)]
struct Running {
    next: u64,
    chats: HashMap<u64, String>,
}

#[derive(Default, Clone)]
pub struct Builds(Arc<(Mutex<Running>, Condvar)>);

pub fn built_with_siblings<T, F>(
    builds: &Builds,
    chat: String,
    build: F,
) -> std::io::Result<JoinHandle<T>>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let shared = builds.0.clone();
    let id = {
        let mut state = shared.0.lock().unwrap_or_else(|e| e.into_inner());
        let id = state.next;
        state.next = id.wrapping_add(1);
        state.chats.insert(id, chat.clone());
        id
    };
    let result = thread::Builder::new()
        .name("notice-builder".into())
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(build));
            let (lock, done) = &*shared;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.chats.remove(&id);
            done.notify_all();
            if result.is_ok() {
                let siblings: Vec<_> = state
                    .chats
                    .iter()
                    .filter_map(|(&other, c)| (c == &chat).then_some(other))
                    .collect();
                while siblings.iter().any(|n| state.chats.contains_key(n)) {
                    state = done.wait(state).unwrap_or_else(|e| e.into_inner());
                }
            }
            drop(state);
            result.unwrap_or_else(|e| resume_unwind(e))
        });
    if result.is_err() {
        builds
            .0
             .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .chats
            .remove(&id);
        builds.0 .1.notify_all();
    }
    result
}
