//! Side prompts run only on the explicitly selected, authorized session owner.
use serde_json::Value;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

pub const SIDE_EVENTS: [&str; 2] = ["background.complete", "btw.complete"];
pub const DISCONNECTED: &str = "Gateway disconnected. Turn outcome is unknown. Resume the printed session ID to check whether it completed or was interrupted. Do not resend the work.";

pub fn connection_for<T: ?Sized>(
    connection: Option<&T>,
    session_open: bool,
    finalized: bool,
) -> Option<&T> {
    connection.filter(|_| session_open && !finalized)
}

pub trait SideConnection {
    /// Reject unauthorized verbs and bind the returned epoch to this exact request.
    fn call_tagged(
        &self,
        method: &str,
        session_id: &str,
        text: &str,
    ) -> Result<(Value, u64), String>;
    /// Include early completions already buffered for this task and epoch.
    fn side_waiter(&self, id: &str, epoch: u64) -> Result<Receiver<Value>, String>;
    fn drop_side_waiter(&self, id: &str, epoch: u64);
    fn closed(&self) -> bool;
    fn epoch(&self) -> u64;
}

pub struct Pending<'a> {
    connection: &'a dyn SideConnection,
    task_id: String,
    epoch: u64,
    inbox: Receiver<Value>,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.connection.drop_side_waiter(&self.task_id, self.epoch);
    }
}

impl Pending<'_> {
    pub fn task_id(&self) -> &str {
        &self.task_id
    }

    pub fn wait(self) -> Result<String, String> {
        loop {
            match self.inbox.recv_timeout(Duration::from_secs(1)) {
                Ok(payload) => {
                    let answer = payload["text"].as_str().unwrap_or_default();
                    if let Some(error) = answer.strip_prefix("error: ") {
                        return Err(error.to_owned());
                    }
                    return Ok(answer.to_owned());
                }
                Err(RecvTimeoutError::Timeout)
                    if !self.connection.closed() && self.connection.epoch() == self.epoch => {}
                Err(_) => return Err(DISCONNECTED.into()),
            }
        }
    }
}

pub fn start<'a>(
    connection: &'a dyn SideConnection,
    session_id: &str,
    verb: &str,
    text: &str,
) -> Result<Pending<'a>, String> {
    if !matches!(verb, "background" | "btw") || session_id.trim().is_empty() {
        return Err("invalid side request".into());
    }
    let method = format!("prompt.{verb}");
    let (result, epoch) = connection.call_tagged(&method, session_id, text)?;
    let task_id = result["task_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("{method} returned no task id"))?
        .to_owned();
    let inbox = connection.side_waiter(&task_id, epoch)?;
    Ok(Pending {
        connection,
        task_id,
        epoch,
        inbox,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;

    struct Fake(Option<&'static str>, Cell<u32>);

    impl SideConnection for Fake {
        fn call_tagged(&self, _: &str, _: &str, _: &str) -> Result<(Value, u64), String> {
            Ok((json!({"task_id":"t"}), 7))
        }
        fn side_waiter(&self, id: &str, epoch: u64) -> Result<Receiver<Value>, String> {
            assert_eq!((id, epoch), ("t", 7));
            let (tx, rx) = std::sync::mpsc::channel();
            if let Some(text) = self.0 {
                tx.send(json!({"text":text})).unwrap();
            }
            Ok(rx)
        }
        fn drop_side_waiter(&self, _: &str, epoch: u64) {
            assert_eq!(epoch, 7);
            self.1.set(self.1.get() + 1);
        }
        fn closed(&self) -> bool {
            false
        }
        fn epoch(&self) -> u64 {
            8
        }
    }

    #[test]
    fn dropping_an_unread_background_answer_releases_its_waiter() {
        let c = Fake(Some("done"), Cell::new(0));
        assert!(connection_for(Some(&c), false, false).is_none());
        assert!(connection_for(Some(&c), true, false).is_some());
        let p = start(&c, "s", "background", "q").unwrap();
        assert_eq!(p.task_id(), "t");
        assert_eq!(c.1.get(), 0);
        drop(p);
        assert_eq!(c.1.get(), 1);
    }

    #[test]
    fn prior_epoch_buffer_or_disconnect_never_retries() {
        for (text, expected) in [
            (Some("ok"), Ok("ok".to_owned())),
            (Some("error: unavailable"), Err("unavailable".to_owned())),
            (None, Err(DISCONNECTED.to_owned())),
        ] {
            let c = Fake(text, Cell::new(0));
            let p = start(&c, "s", "btw", "q").unwrap();
            assert_eq!(p.wait(), expected);
            assert_eq!(c.1.get(), 1);
            assert!(connection_for(Some(&c), true, true).is_none());
        }
    }
}
