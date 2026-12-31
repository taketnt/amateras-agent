//! Only a confirmed owner restart opens a bounded successor wait.
use super::gateway_client::Failure;
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum OpenError {
    Rpc(Failure),
    Unavailable { state: String, reason: String },
    Stopped,
    TimedOut,
}

impl From<Failure> for OpenError {
    fn from(err: Failure) -> Self {
        Self::Rpc(err)
    }
}

pub fn owner_restarting(error: &OpenError) -> bool {
    match error {
        OpenError::Rpc(Failure::Refusal { reason, .. }) => {
            matches!(reason.as_str(), "runtime_draining" | "runtime_retired")
        }
        OpenError::Unavailable { state, .. } => state == "draining",
        _ => false,
    }
}

pub fn restartable(error: &OpenError) -> bool {
    owner_restarting(error)
        || match error {
            OpenError::Unavailable { state, reason } => {
                state == "starting"
                    || matches!(
                        reason.as_str(),
                        "invalid_control_peer"
                            | "incomplete_control_response"
                            | "invalid_control_response"
                    )
            }
            OpenError::Rpc(Failure::Disconnected | Failure::Timeout) => true,
            // The native transport also uses NotSent for local authorization failures.
            _ => false,
        }
}

pub trait Wait {
    fn elapsed(&self) -> Duration;
    fn announced(&mut self);
    fn stopped(&self) -> bool;
    fn wait_or_stop(&mut self, delay: Duration) -> bool;
    fn jitter(&mut self, delay: Duration) -> Duration;
}

/// Only for reopening a session or repeating an idempotent, already prepared request.
pub fn wait_for_successor<T>(
    host: &mut impl Wait,
    budget: Duration,
    mut attempt: impl FnMut(Option<Duration>) -> Result<T, OpenError>,
) -> Result<T, OpenError> {
    let mut deadline: Option<Duration> = None;
    let mut delay = Duration::from_millis(500);
    loop {
        if host.stopped() {
            return Err(OpenError::Stopped);
        }
        let left = deadline.map(|end| end.saturating_sub(host.elapsed()));
        if left == Some(Duration::ZERO) {
            return Err(OpenError::TimedOut);
        }
        match attempt(left) {
            Ok(value) => return Ok(value),
            Err(err) if deadline.is_none() && owner_restarting(&err) => {
                host.announced();
                deadline = Some(host.elapsed().saturating_add(budget));
            }
            Err(err) if deadline.is_some() && restartable(&err) => {}
            Err(err) => return Err(err),
        }
        let remaining = deadline
            .ok_or(OpenError::TimedOut)?
            .saturating_sub(host.elapsed());
        if remaining.is_zero() {
            return Err(OpenError::TimedOut);
        }
        let sleep = host
            .jitter(delay)
            .clamp(delay / 2, delay + delay / 2)
            .min(remaining);
        if host.wait_or_stop(sleep) {
            return Err(OpenError::Stopped);
        }
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

crate::native::failure::named! {
    SuccessorWaitStopped: ["GatewayClientError", "ValueError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Clock(Duration, usize);
    impl Wait for Clock {
        fn elapsed(&self) -> Duration {
            self.0
        }
        fn announced(&mut self) {
            self.1 += 1;
        }
        fn stopped(&self) -> bool {
            false
        }
        fn wait_or_stop(&mut self, d: Duration) -> bool {
            self.0 += d;
            false
        }
        fn jitter(&mut self, d: Duration) -> Duration {
            d
        }
    }

    #[test]
    fn no_blind_replay_after_a_disconnect() {
        let mut c = Clock::default();
        let lost = wait_for_successor::<()>(&mut c, Duration::from_secs(10), |_| {
            Err(Failure::Disconnected.into())
        });
        assert_eq!(lost, Err(OpenError::Rpc(Failure::Disconnected)));
        assert_eq!(c.1, 0);
    }

    #[test]
    fn bounded_retry_after_confirmed_drain() {
        let mut c = Clock::default();
        let result = wait_for_successor::<()>(&mut c, Duration::from_secs(1), |left| {
            if left.is_none() {
                Err(OpenError::Unavailable {
                    state: "draining".into(),
                    reason: String::new(),
                })
            } else {
                Err(Failure::Timeout.into())
            }
        });
        assert_eq!(result, Err(OpenError::TimedOut));
        assert_eq!(c.0, Duration::from_secs(1));
        assert_eq!(c.1, 1);
    }
}
