//! An explicit route into a parked profile never falls back to another profile.
use super::{bot_peer_notices::automatic_notices_allowed, session_contract::AuthorityRefusal};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
pub const PARKED_ROUTE_NOTICE: &str =
    "The agent is currently unavailable; please resend your message in a moment.";
pub const PARKED_NOTICE_WINDOW: Duration = Duration::from_secs(60);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParkedRouteRefused;
impl ParkedRouteRefused {
    pub const CODE: &'static str = "profile_parked";
    pub const STATUS: u16 = 503;
    pub const HEADERS: [(&'static str, &'static str); 1] = [("Retry-After", "30")];
}
pub fn parked_profile_refusal() -> AuthorityRefusal {
    AuthorityRefusal::with_context(
        "runtime_draining",
        Some("profile"),
        Some("the routed profile is parked"),
    )
}
#[derive(Default)]
pub struct RetryableIngress {
    refused: bool,
}
impl RetryableIngress {
    pub fn finish(self) -> Result<(), ParkedRouteRefused> {
        if self.refused {
            Err(ParkedRouteRefused)
        } else {
            Ok(())
        }
    }
}
pub fn retryable_ingress<T>(
    operation: impl FnOnce(&mut RetryableIngress) -> T,
) -> Result<T, ParkedRouteRefused> {
    let mut scope = RetryableIngress::default();
    let value = operation(&mut scope);
    scope.finish()?;
    Ok(value)
}
#[derive(Default)]
pub struct ParkedNotices {
    sent: HashMap<(String, String, String), Instant>,
}
impl ParkedNotices {
    pub fn refuse_parked_route(
        &mut self,
        source: &Value,
        profile: &str,
        reply_to: Option<&str>,
        retry: Option<&mut RetryableIngress>,
        now: Instant,
    ) -> Option<Value> {
        if let Some(scope) = retry {
            scope.refused = true;
            return None;
        }
        if !automatic_notices_allowed(source) || profile.is_empty() {
            return None;
        }
        let platform = source["platform"].as_str()?;
        let chat = source["chat_id"].as_str().filter(|id| !id.is_empty())?;
        let key = (profile.into(), platform.into(), chat.into());
        self.sent
            .retain(|_, sent| now.saturating_duration_since(*sent) < PARKED_NOTICE_WINDOW);
        if self.sent.contains_key(&key) {
            return None;
        }
        self.sent.insert(key, now);
        Some(
            json!({"chat_id":chat,"text":PARKED_ROUTE_NOTICE,"reply_to":reply_to.or_else(||source["message_id"].as_str()),
            "metadata":{"interim":true,"thread_id":source["thread_id"]}}),
        )
    }
    pub fn drop_rejected_route(
        &mut self,
        source: &Value,
        profile: &str,
        parked: bool,
        retry: Option<&mut RetryableIngress>,
    ) -> Option<Value> {
        if !parked {
            return None;
        }
        self.refuse_parked_route(source, profile, None, retry, Instant::now())
    }
}

pub const PARKED_NOTICE_WINDOW_S: f64 = 60.0;
