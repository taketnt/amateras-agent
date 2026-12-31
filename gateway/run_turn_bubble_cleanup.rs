//! Snapshot temporary progress messages before handing the turn back.
use super::{
    platforms::base_post_delivery::{run_post_delivery_callback, Callback},
    turn_context::TurnContext,
};
use serde_json::Value;
use std::time::Duration;
pub const DELETE_TIMEOUT_SECONDS: u64 = 10;
pub const DELETE_TIMEOUT: Duration = Duration::from_secs(DELETE_TIMEOUT_SECONDS);

/// The host waits on all sender handles against one deadline, not one per sender.
pub fn settle_turn_senders<T>(
    tasks: &[T],
    cancel: impl Fn(&T),
    wait_all: impl FnOnce(&[T], Duration),
    finished: impl Fn(&T) -> bool,
) -> usize {
    if tasks.is_empty() {
        return 0;
    }
    for task in tasks {
        cancel(task)
    }
    wait_all(tasks, DELETE_TIMEOUT);
    let mut pending = 0;
    for task in tasks {
        if !finished(task) {
            cancel(task);
            pending += 1
        }
    }
    pending
}

pub struct BubbleCleanup {
    pub session_key: String,
    pub generation: i64,
    pub chat_id: String,
    pub message_ids: Vec<String>,
}
pub fn register_bubble_cleanup(
    response: &Value,
    ctx: &TurnContext,
    cleanup_progress: bool,
    adapter_supports_callback: bool,
) -> Option<BubbleCleanup> {
    if !cleanup_progress
        || !adapter_supports_callback
        || !response.is_object()
        || response["failed"] == true
        || ctx.session_key().is_empty()
        || !ctx.still_current()
    {
        return None;
    }
    let chat_id = ctx.source["chat_id"]
        .as_str()
        .filter(|s| !s.is_empty())?
        .to_owned();
    let message_ids = ctx.progress.lock().ok()?.cleanup_msg_ids.clone();
    if message_ids.is_empty() {
        return None;
    }
    Some(BubbleCleanup {
        session_key: ctx.session_key().into(),
        generation: ctx.generation(),
        chat_id,
        message_ids,
    })
}
impl BubbleCleanup {
    /// A callback receives only the captured IDs, never the next turn's progress.
    pub fn after_delivery(
        self,
        session_key: &str,
        generation: i64,
        delivered: bool,
        host: impl FnOnce(Self, Duration) + Send + 'static,
    ) -> bool {
        if !delivered || session_key != self.session_key || generation != self.generation {
            return false;
        }
        let mut callback: Option<Callback> = Some(Box::new(move || host(self, DELETE_TIMEOUT)));
        run_post_delivery_callback(&mut callback, DELETE_TIMEOUT);
        true
    }
}

crate::native::inputs::fields! {
    Response {
        failed,
    }
}
