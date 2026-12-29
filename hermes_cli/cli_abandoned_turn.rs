//! Settle interrupted turns before allowing the next message to run.
use super::{single_query_steer::pop_pending_steer, terminal_breadcrumbs::write_breadcrumb};
use crate::approval::yolo::SessionFlags;
use serde_json::Value;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const LEASE_WAIT: Duration = Duration::from_secs(1800);

#[derive(Debug, PartialEq)]
pub enum PendingInput {
    Text(String),
    Voice(String),
    Images(String, Vec<Value>),
    /// Must bypass command and shell interpretation, including leading slash or bang.
    LiteralSteer(String),
}

#[derive(Default)]
pub struct Conversation {
    pub session_id: String,
    pub history: Vec<Value>,
    pub pending_title: Option<String>,
    pub pending_input: VecDeque<PendingInput>,
    pub flags: SessionFlags,
}

pub struct AbandonedTurn {
    pub turn_id: u64,
    pub owner_id: u64,
    pub settled_session: Option<String>,
}

pub trait TurnWorker {
    fn is_alive(&self) -> bool;
    fn wait(&mut self, timeout: Duration);
    fn should_exit(&self) -> bool;
    fn clear_owner_interrupt(&mut self);
    fn live_session_id(&self) -> Option<String>;
    fn result(&mut self) -> &mut Value;
    fn notice(&mut self, message: &str);
}

pub fn stamp_settled_session(record: &mut AbandonedTurn, turn_id: u64, cli: &Conversation) {
    if record.turn_id == turn_id {
        record.settled_session = Some(cli.session_id.clone());
    }
}

pub fn adopt_turn_state(
    cli: &mut Conversation,
    result: &Value,
    live: Option<&str>,
    config: &Value,
) {
    if let Some(rows) = result["messages"].as_array() {
        cli.history.clone_from(rows);
    }
    if let Some(child) = live.filter(|s| !s.is_empty() && *s != cli.session_id.as_str()) {
        cli.flags.transfer_session_yolo(&cli.session_id, child);
        cli.session_id = child.to_owned();
        write_breadcrumb(child, None, config);
        cli.pending_title = None;
    }
}

pub fn deliver_leftover_steer(cli: &mut Conversation, result: &mut Value) -> Option<String> {
    let mut messages = Vec::new();
    pop_pending_steer(result, &mut messages);
    let text = messages.pop()?;
    let mut preview: String = text.chars().take(60).collect();
    if text.chars().nth(60).is_some() {
        preview.push_str("...");
    }
    cli.pending_input
        .push_back(PendingInput::LiteralSteer(text));
    Some(preview)
}

pub fn take_leftover_steers(cli: &mut Conversation) -> Vec<String> {
    let mut taken = Vec::new();
    cli.pending_input.retain(|item| {
        if let PendingInput::LiteralSteer(text) = item {
            taken.push(text.clone());
            return false;
        }
        true
    });
    taken
}

pub fn defer_message(cli: &mut Conversation, text: String, images: &[Value], voice: bool) {
    let input = if !images.is_empty() {
        PendingInput::Images(text, images.to_vec())
    } else if voice {
        PendingInput::Voice(text)
    } else {
        PendingInput::Text(text)
    };
    cli.pending_input.push_front(input);
}

/// A different owner may proceed only through its normal independent session lease.
pub fn wait_for_abandoned_turn<W: TurnWorker>(
    cli: &mut Conversation,
    pending: &mut Option<(AbandonedTurn, W)>,
    current_owner: u64,
    config: &Value,
    timeout: Duration,
) -> bool {
    let Some((record, worker)) = pending.as_mut() else {
        return true;
    };
    let same_owner = current_owner == record.owner_id;
    if worker.is_alive() {
        let hint = if same_owner {
            " (Ctrl+C stops it now)"
        } else {
            ""
        };
        worker.notice(&format!(
            "⏳ Waiting for the interrupted turn to stop before sending your message{hint}..."
        ));
        let start = Instant::now();
        let bound = timeout.min(LEASE_WAIT);
        while worker.is_alive() && !worker.should_exit() {
            let remaining = bound.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                break;
            }
            worker.wait(remaining.min(Duration::from_millis(200)));
        }
        if worker.is_alive() {
            if same_owner {
                worker.notice("The interrupted turn is still running; your message stays queued.");
                return false;
            }
            *pending = None;
            return true;
        }
    }
    worker.clear_owner_interrupt();
    if record.settled_session.as_deref() == Some(cli.session_id.as_str()) {
        let live = worker.live_session_id();
        adopt_turn_state(cli, worker.result(), live.as_deref(), config);
    }
    if let Some(preview) = deliver_leftover_steer(cli, worker.result()) {
        worker.notice(&format!("Delivering leftover steer: {preview}"));
    }
    *pending = None;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Worker(bool, Value);
    impl TurnWorker for Worker {
        fn is_alive(&self) -> bool {
            self.0
        }
        fn wait(&mut self, _: Duration) {
            self.0 = false;
        }
        fn should_exit(&self) -> bool {
            false
        }
        fn clear_owner_interrupt(&mut self) {
            assert!(!self.0);
        }
        fn live_session_id(&self) -> Option<String> {
            Some("child".into())
        }
        fn result(&mut self) -> &mut Value {
            &mut self.1
        }
        fn notice(&mut self, _: &str) {}
    }

    #[test]
    fn timeout_then_explicit_resume_owns_history() {
        let mut cli = Conversation {
            session_id: "old".into(),
            ..Default::default()
        };
        let mut record = AbandonedTurn {
            turn_id: 5,
            owner_id: 9,
            settled_session: None,
        };
        stamp_settled_session(&mut record, 5, &cli);
        let worker = Worker(true, json!({"messages":["stale"],"pending_steer":"/new"}));
        let mut pending = Some((record, worker));
        assert!(!wait_for_abandoned_turn(
            &mut cli,
            &mut pending,
            9,
            &Value::Null,
            Duration::ZERO
        ));
        cli.session_id = "resumed".into();
        pending.as_mut().unwrap().1 .0 = false;
        assert!(wait_for_abandoned_turn(
            &mut cli,
            &mut pending,
            9,
            &Value::Null,
            Duration::ZERO
        ));
        assert!(pending.is_none());
        assert_eq!(cli.session_id, "resumed");
        assert!(cli.history.is_empty());
        defer_message(&mut cli, "hello".into(), &[], true);
        assert_eq!(take_leftover_steers(&mut cli), vec!["/new"]);
        assert!(take_leftover_steers(&mut cli).is_empty());
        assert_eq!(
            cli.pending_input.front(),
            Some(&PendingInput::Voice("hello".into()))
        );
    }

    #[test]
    fn compression_rotation_adopts_child() {
        let mut cli = Conversation {
            pending_title: Some("title".into()),
            ..Default::default()
        };
        let cfg = json!({"session":{"terminal_continue":false}});
        adopt_turn_state(
            &mut cli,
            &json!({"messages":["hello"]}),
            Some("child"),
            &cfg,
        );
        assert_eq!(cli.history, vec![json!("hello")]);
        assert_eq!(cli.session_id, "child");
        assert!(cli.pending_title.is_none());
    }
}
