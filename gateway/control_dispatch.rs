//! Independent work queues keep long-lived requests from blocking ordinary controls.
use serde_json::Value;
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
};
type Job = Box<dyn FnOnce() + Send>;
struct Pool {
    queue: mpsc::Sender<Job>,
}
impl Pool {
    fn new(name: &str, width: usize, closed: Arc<AtomicBool>) -> io::Result<Self> {
        let (queue, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..width.max(1) {
            let receiver = rx.clone();
            let stop = closed.clone();
            thread::Builder::new()
                .name(format!("gateway-{name}-{i}"))
                .spawn(move || loop {
                    let job = receiver.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok(task) = job else { break };
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
                })?;
        }
        Ok(Self { queue })
    }
}
pub struct ControlRequestDispatcher {
    controls: Pool,
    producer: Pool,
    fire: Pool,
    now: Pool,
    closed: Arc<AtomicBool>,
}
impl ControlRequestDispatcher {
    pub fn new(width: usize) -> io::Result<Self> {
        let closed = Arc::new(AtomicBool::new(false));
        let pool = |name| Pool::new(name, width, closed.clone());
        Ok(Self {
            controls: pool("control")?,
            producer: pool("hosted-producer")?,
            fire: pool("cron-fire")?,
            now: pool("cron-run-now")?,
            closed,
        })
    }
    pub fn dispatch(
        &self,
        raw: Vec<u8>,
        peer: Option<String>,
        handler: impl FnOnce(&[u8], Option<&str>) -> Vec<u8> + Send + 'static,
    ) -> io::Result<mpsc::Receiver<Vec<u8>>> {
        let request = serde_json::from_slice::<Value>(&raw).unwrap_or_default();
        let pool = match request["verb"].as_str() {
            Some("hosted-producer") => &self.producer,
            Some("cron-fire") => &self.fire,
            Some("cron-run-now") => &self.now,
            _ => &self.controls,
        };
        let (tx, rx) = mpsc::channel();
        pool.queue
            .send(Box::new(move || {
                let _ = tx.send(handler(&raw, peer.as_deref()));
            }))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(rx)
    }
    pub fn close(self) {
        self.closed.store(true, Ordering::Release)
    }
}

#[test]
fn control_workers_isolate_verbs_and_preserve_raw_input() {
    let dispatcher = ControlRequestDispatcher::new(1).unwrap();
    for (request, pool) in [
        (r#"{"verb":"hosted-producer"}"#, "hosted-producer"),
        (r#"{"verb":"cron-fire"}"#, "cron-fire"),
        (r#"{"verb":"cron-run-now"}"#, "cron-run-now"),
        ("invalid", "control"),
        (r#"{"verb":null}"#, "control"),
    ] {
        let response = dispatcher
            .dispatch(
                request.as_bytes().to_vec(),
                Some("peer".into()),
                move |raw, peer| {
                    assert_eq!(peer, Some("peer"));
                    assert_eq!(
                        thread::current().name(),
                        Some(format!("gateway-{pool}-0").as_str())
                    );
                    raw.to_vec()
                },
            )
            .unwrap();
        assert_eq!(response.recv().unwrap(), request.as_bytes());
    }
    dispatcher.close();
}

crate::native::inputs::fields! {
    Request {
        verb,
    }
}
