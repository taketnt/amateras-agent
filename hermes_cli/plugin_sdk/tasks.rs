//! One lazily created executor per activation. Dropping the futures cancels unfinished jobs.
use std::{
    future::Future,
    pin::Pin,
    sync::{mpsc, Arc, Mutex},
    task::{Context, Poll, Wake, Waker},
    thread,
    time::Duration,
};
type Task = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'static>>;
enum Command {
    Start(String, Task),
    Close,
}
struct Signal(thread::Thread);
impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}
struct Worker {
    sender: mpsc::Sender<Command>,
    thread: thread::Thread,
    done: mpsc::Receiver<()>,
}
#[derive(Default)]
struct State {
    worker: Option<Worker>,
    closed: bool,
}
pub struct SetupTasks {
    name: String,
    state: Mutex<State>,
    failed: Arc<Mutex<Vec<String>>>,
}
impl SetupTasks {
    pub fn new(plugin_id: &str) -> Self {
        Self {
            name: format!("plugin:{plugin_id}"),
            state: Mutex::default(),
            failed: Arc::default(),
        }
    }
    fn start(&self) -> Result<Worker, &'static str> {
        let (sender, receiver) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let failed = self.failed.clone();
        let handle = thread::Builder::new()
            .name(self.name.clone())
            .spawn(move || {
                let waker = Waker::from(Arc::new(Signal(thread::current())));
                let mut cx = Context::from_waker(&waker);
                let mut tasks = Vec::new();
                'worker: loop {
                    loop {
                        match receiver.try_recv() {
                            Ok(Command::Start(name, task)) => tasks.push((name, task)),
                            Ok(Command::Close) | Err(mpsc::TryRecvError::Disconnected) => {
                                break 'worker
                            }
                            Err(mpsc::TryRecvError::Empty) => break,
                        }
                    }
                    tasks.retain_mut(|(name, task)| {
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            task.as_mut().poll(&mut cx)
                        })) {
                            Ok(Poll::Pending) => true,
                            Ok(Poll::Ready(Ok(()))) => false,
                            _ => {
                                if let Ok(mut errors) = failed.lock() {
                                    errors.push(name.clone());
                                }
                                false
                            }
                        }
                    });
                    thread::park();
                }
                drop(tasks);
                let _ = finished.send(());
            })
            .map_err(|_| "cannot start plugin executor")?;
        Ok(Worker {
            sender,
            thread: handle.thread().clone(),
            done,
        })
    }
    pub fn spawn(
        &self,
        task: impl Future<Output = Result<(), String>> + Send + 'static,
        name: Option<&str>,
    ) -> Result<(), &'static str> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "plugin executor unavailable")?;
        if state.closed {
            return Err("plugin unloaded");
        }
        if state.worker.is_none() {
            state.worker = Some(self.start()?);
        }
        let w = state.worker.as_ref().ok_or("plugin executor unavailable")?;
        w.sender
            .send(Command::Start(
                name.filter(|s| !s.is_empty()).unwrap_or(&self.name).into(),
                Box::pin(task),
            ))
            .map_err(|_| "plugin executor stopped")?;
        w.thread.unpark();
        Ok(())
    }
    pub fn failures(&self) -> Vec<String> {
        self.failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn close(&self) {
        let worker = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.closed = true;
            state.worker.take()
        };
        if let Some(w) = worker {
            let _ = w.sender.send(Command::Close);
            w.thread.unpark();
            if w.thread.id() != thread::current().id() {
                let _ = w.done.recv_timeout(Duration::from_secs(2));
            }
        }
    }
}
impl Drop for SetupTasks {
    fn drop(&mut self) {
        self.close();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle() {
        let jobs = SetupTasks::new("x");
        let (send, recv) = mpsc::channel();
        jobs.spawn(
            async move { send.send(()).map_err(|_| String::from("closed")) },
            None,
        )
        .unwrap();
        recv.recv_timeout(Duration::from_secs(2)).unwrap();
        jobs.close();
        jobs.close();
        assert!(jobs.spawn(async { Ok(()) }, None).is_err());
    }
}
