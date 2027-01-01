//! Out-of-process delivery and reconnect handoff. A timeout or partial
//! transfer must not create a second obligation for the same text.
use super::delivery_outcome::Target;
use std::time::Duration;

pub struct StandaloneRequest<'a, P> {
    pub job_id: &'a str,
    pub target: &'a Target,
    pub content: &'a str,
    pub media: &'a [(P, bool)],
    pub notify: bool,
    pub force_document: bool,
    pub timeout: Duration,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendResult {
    Delivered { warnings: Vec<String> },
    Rejected { error: String, permanent: bool },
    Partial(String),
    Uncertain(String),
    TimedOut,
    Shutdown,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveRejection {
    pub error: String,
    pub retryable: bool,
    pub reconnect_only: bool,
}
impl LiveRejection {
    pub fn permits_reconnect(&self) -> bool {
        self.reconnect_only || (self.retryable && self.error == "Not connected")
    }
}
pub struct ReconnectObligation<'a> {
    pub session_key: String,
    pub source: String,
    pub target: &'a Target,
    pub content: &'a str,
    pub reason: &'a str,
}
pub trait StandaloneSender<P> {
    /// The implementation must enforce timeout, mask any incoming session
    /// credentials, and use only the supplied validated attachments.
    fn send(&self, request: &StandaloneRequest<'_, P>) -> SendResult;
    fn shutting_down(&self) -> bool {
        false
    }
    /// Return true only after the text obligation has been durably recorded.
    fn record_reconnect(&self, _obligation: ReconnectObligation<'_>) -> bool {
        false
    }
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Disposition {
    pub reached: bool,
    pub unverified: bool,
    pub errors: Vec<String>,
}
pub fn standalone_send<P>(
    sender: &dyn StandaloneSender<P>,
    request: &StandaloneRequest<'_, P>,
) -> SendResult {
    if sender.shutting_down() {
        return SendResult::Shutdown;
    }
    if request.content.trim().is_empty() && request.media.is_empty() {
        return SendResult::Rejected {
            error: "empty text and no media".into(),
            permanent: true,
        };
    }
    sender.send(request)
}
pub fn queue_for_live_reconnect<P>(
    sender: &dyn StandaloneSender<P>,
    request: &StandaloneRequest<'_, P>,
    live: &LiveRejection,
) -> bool {
    if !live.permits_reconnect() || request.content.trim().is_empty() {
        return false;
    }
    let t = request.target;
    let mut session_key = format!("cron:{}:{}", t.platform, t.chat_id);
    if let Some(thread) = t.thread_id.as_ref().filter(|s| !s.is_empty()) {
        session_key.push(':');
        session_key.push_str(thread)
    }
    sender.record_reconnect(ReconnectObligation {
        session_key,
        source: format!("job:{}", request.job_id),
        target: t,
        content: request.content,
        reason: &live.error,
    })
}
pub fn deliver_standalone<P>(
    sender: &dyn StandaloneSender<P>,
    request: &StandaloneRequest<'_, P>,
    live: Option<&LiveRejection>,
) -> Disposition {
    let target = format!("{}:{}", request.target.platform, request.target.chat_id);
    let mut out = Disposition::default();
    let result = standalone_send(sender, request);
    if !matches!(result, SendResult::Delivered { .. }) {
        if let Some(rejection) = live {
            out.errors.push(format!(
                "live adapter delivery to {target} failed: {}",
                rejection.error
            ))
        }
    }
    match result {
        SendResult::Delivered { warnings } => {
            out.reached = true;
            out.errors.extend(
                warnings
                    .into_iter()
                    .map(|w| format!("delivery warning: {w} (target {target})")),
            )
        }
        SendResult::Rejected { error, permanent } => {
            out.errors
                .push(format!("delivery to {target} failed: {error}"));
            if !permanent && live.is_some_and(|r| queue_for_live_reconnect(sender, request, r)) {
                out.reached = true;
                let mut note = format!(
                    "queued text for {target} for redelivery once the live adapter reconnects"
                );
                if !request.media.is_empty() {
                    note.push_str(&format!(
                        " ({} attachment(s) not queued)",
                        request.media.len()
                    ))
                }
                out.errors.push(note);
            }
        }
        SendResult::TimedOut => {
            out.reached = true;
            out.unverified = true;
            out.errors.push(format!(
                "standalone send to {target} timed out after {}s (the send may still be in flight)",
                request.timeout.as_secs_f64()
            ))
        }
        SendResult::Partial(msg) | SendResult::Uncertain(msg) => {
            out.reached = true;
            out.unverified = true;
            out.errors.push(format!("delivery to {target}: {msg}"))
        }
        SendResult::Shutdown => out
            .errors
            .push(format!("delivery to {target} skipped during shutdown")),
    }
    out
}
crate::native::inputs::required! {
    Job {
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    struct Sender(SendResult, Cell<usize>);
    impl StandaloneSender<()> for Sender {
        fn send(&self, _: &StandaloneRequest<'_, ()>) -> SendResult {
            self.0.clone()
        }
        fn record_reconnect(&self, o: ReconnectObligation<'_>) -> bool {
            assert_eq!(o.session_key, "cron:slack:C:t");
            self.1.set(self.1.get() + 1);
            true
        }
    }
    #[test]
    fn replay_requires_both_lanes_to_have_rejected_before_send() {
        let t = Target {
            platform: "slack".into(),
            chat_id: "C".into(),
            thread_id: Some("t".into()),
        };
        let req = StandaloneRequest {
            job_id: "j",
            target: &t,
            content: "text",
            media: &[((), false)],
            notify: true,
            force_document: false,
            timeout: Duration::from_secs(10),
        };
        let mut live = LiveRejection {
            error: "Not connected".into(),
            retryable: true,
            reconnect_only: false,
        };
        for outcome in [
            SendResult::Partial("1/2".into()),
            SendResult::Uncertain("unknown".into()),
            SendResult::TimedOut,
            SendResult::Shutdown,
            SendResult::Rejected {
                error: "denied".into(),
                permanent: true,
            },
        ] {
            let sender = Sender(outcome, Cell::new(0));
            deliver_standalone(&sender, &req, Some(&live));
            assert_eq!(sender.1.get(), 0);
        }
        let sender = Sender(
            SendResult::Rejected {
                error: "offline".into(),
                permanent: false,
            },
            Cell::new(0),
        );
        let result = deliver_standalone(&sender, &req, Some(&live));
        assert!(result.reached);
        assert!(result.errors.last().unwrap().contains("not queued"));
        assert_eq!(sender.1.get(), 1);
        live.error = "connection reset".into();
        deliver_standalone(&sender, &req, Some(&live));
        assert_eq!(sender.1.get(), 1);
    }
}
