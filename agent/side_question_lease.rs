//! One-use grants bound to the original profile and turn. Tokens supplied by a trusted host.
use std::collections::BTreeMap;
struct Lease {
    home: String,
    turn: String,
    expires: u64,
}
#[derive(Default)]
pub struct Grants(BTreeMap<String, Lease>);
impl Grants {
    pub fn issue(
        &mut self,
        token: &str,
        home: &str,
        turn: &str,
        now: u64,
        interactive_consent: bool,
    ) -> bool {
        self.0.retain(|_, lease| lease.expires >= now);
        if !interactive_consent
            || [token, home, turn].iter().any(|s| s.trim().is_empty())
            || self.0.contains_key(token)
        {
            return false;
        }
        self.0.insert(
            token.into(),
            Lease {
                home: home.into(),
                turn: turn.into(),
                expires: now.saturating_add(60),
            },
        );
        true
    }
    pub(super) fn take(
        &mut self,
        token: &str,
        home: &str,
        turn: &str,
        prompt: &str,
        now: u64,
    ) -> Result<(), &'static str> {
        let lease = self.0.remove(token).ok_or("unknown_token")?;
        if now > lease.expires {
            return Err("expired");
        }
        if lease.home != home || lease.turn != turn {
            return Err("turn_moved_on");
        }
        if prompt.trim().is_empty() || prompt.chars().count() > 4096 {
            return Err("bad_prompt");
        }
        Ok(())
    }
}

pub fn matches_event_platforms(value: &str) -> bool {
    matches!(value, "cron" | "subagent" | "webhook" | "msgraph_webhook")
}

pub const LEASE_TTL_SECONDS: f64 = 60.0;
pub const MAX_PROMPT_CHARS: usize = 4096;
pub const DEFAULT_TIMEOUT_SECONDS: f64 = 15.0;
pub const MAX_TIMEOUT_SECONDS: f64 = 60.0;
