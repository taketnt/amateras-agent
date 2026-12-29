//! Construct notices outside the polling thread. Once a build returns, wait
//! only for siblings already building for that chat. Finished builds are
//! removed before waiting so two siblings can never wait on each other.
use std::{
    collections::HashMap,
    future::Future,
    io,
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    pin::Pin,
    sync::{Arc, Condvar, Mutex},
    task::{Context, Poll, Waker},
};

#[derive(Default)]
struct Active {
    next: u64,
    tasks: HashMap<u64, String>,
}

#[derive(Default, Clone)]
pub struct Builds(Arc<(Mutex<Active>, Condvar)>);

struct ResultSlot<T> {
    ready: Option<std::thread::Result<T>>,
    waker: Option<Waker>,
}

pub struct Build<T>(Arc<Mutex<ResultSlot<T>>>);

impl<T> Future for Build<T> {
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut slot = self.0.lock().unwrap();
        match slot.ready.take() {
            Some(Ok(value)) => Poll::Ready(value),
            Some(Err(payload)) => {
                drop(slot);
                resume_unwind(payload)
            }
            None => {
                slot.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

pub fn built_with_siblings<T: Send + 'static>(
    builds: &Builds,
    chat: &str,
    build: impl FnOnce() -> T + Send + 'static,
) -> io::Result<Build<T>> {
    let group = builds.0.clone();
    let id = {
        let mut state = group.0.lock().unwrap();
        let id = state.next;
        state.next = id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("build id exhausted"))?;
        state.tasks.insert(id, chat.to_owned());
        id
    };
    let result = Build(Arc::new(Mutex::new(ResultSlot {
        ready: None,
        waker: None,
    })));
    let output = result.0.clone();
    let started = std::thread::Builder::new().spawn(move || {
        let value = catch_unwind(AssertUnwindSafe(build));
        {
            let mut state = group.0.lock().unwrap();
            let chat = state.tasks.remove(&id).unwrap();
            group.1.notify_all();
            if value.is_ok() {
                let cutoff = state.next;
                while state
                    .tasks
                    .iter()
                    .any(|(&key, owner)| key < cutoff && owner == &chat)
                {
                    state = group.1.wait(state).unwrap();
                }
            }
        }
        let wake = {
            let mut slot = output.lock().unwrap();
            slot.ready = Some(value);
            slot.waker.take()
        };
        if let Some(waker) = wake {
            waker.wake()
        }
    });
    if let Err(error) = started {
        builds.0 .0.lock().unwrap().tasks.remove(&id);
        builds.0 .1.notify_all();
        return Err(error);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, task::Wake, thread};

    struct Notify(thread::Thread);
    impl Wake for Notify {
        fn wake(self: Arc<Self>) {
            self.0.unpark()
        }
    }

    fn wait<T>(mut future: Build<T>) -> T {
        let waker = Waker::from(Arc::new(Notify(thread::current())));
        loop {
            match Pin::new(&mut future).poll(&mut Context::from_waker(&waker)) {
                Poll::Ready(value) => return value,
                Poll::Pending => thread::park(),
            }
        }
    }

    #[test]
    fn waits_for_only_the_same_chat() {
        let builds = Builds::default();
        let (send, receive) = mpsc::channel();
        let slow = built_with_siblings(&builds, "a", move || receive.recv().unwrap()).unwrap();
        let fast = built_with_siblings(&builds, "a", || 2).unwrap();
        let separate = built_with_siblings(&builds, "b", || 3).unwrap();
        assert_eq!(wait(separate), 3);
        let mut state = builds.0 .0.lock().unwrap();
        while state.tasks.len() > 1 {
            state = builds.0 .1.wait(state).unwrap();
        }
        drop(state);
        assert!(fast.0.lock().unwrap().ready.is_none());
        send.send(1).unwrap();
        assert_eq!((wait(fast), wait(slow)), (2, 1));
    }
}
