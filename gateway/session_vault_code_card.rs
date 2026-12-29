//! One-shot local completion signal. The code itself never crosses this boundary.
use super::{
    session_secret_prompt::{LocalAction, LocalPrompt, Operation, Outcome},
    session_vault_prompt::CODE_TIMEOUT_S,
};
use std::{
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};
pub struct CodeRequest {
    action: LocalAction,
    deadline: Instant,
    signal: Condvar,
    result: Mutex<Option<Outcome>>,
}
impl CodeRequest {
    /// Called by the local vault host after accepting the specific operation.
    pub fn open(
        ctx: &LocalPrompt<'_>,
        approved: impl FnOnce(&LocalAction) -> bool,
    ) -> Option<Self> {
        if !ctx.bound(Operation::ConfirmCode) || !approved(ctx.action) {
            return None;
        }
        Some(Self {
            action: ctx.action.clone(),
            deadline: Instant::now() + Duration::from_secs(CODE_TIMEOUT_S),
            signal: Condvar::new(),
            result: Mutex::new(None),
        })
    }
    pub fn submit(
        &self,
        ctx: &LocalPrompt<'_>,
        verified_completion: impl FnOnce(&LocalAction) -> bool,
    ) -> bool {
        if ctx.action != &self.action
            || !ctx.bound(Operation::ConfirmCode)
            || !verified_completion(ctx.action)
        {
            return false;
        }
        let Ok(mut result) = self.result.lock() else {
            return false;
        };
        if result.is_some() || Instant::now() >= self.deadline {
            return false;
        }
        *result = Some(Outcome::Completed);
        self.signal.notify_all();
        true
    }
    pub fn close(&self) {
        let mut result = self.result.lock().unwrap_or_else(|e| e.into_inner());
        result.get_or_insert(Outcome::Cancelled);
        self.signal.notify_all();
    }
    pub fn cancel(&self) {
        *self.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(Outcome::Cancelled);
        self.signal.notify_all();
    }
    pub fn wait(
        &self,
        cancelled: impl Fn(&LocalAction) -> bool,
        mut heartbeat: impl FnMut(),
    ) -> Outcome {
        loop {
            if cancelled(&self.action) {
                self.cancel();
                return Outcome::Cancelled;
            }
            let Ok(mut result) = self.result.lock() else {
                return Outcome::Unavailable;
            };
            if let Some(outcome) = *result {
                return outcome;
            }
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                *result = Some(Outcome::TimedOut);
                return Outcome::TimedOut;
            }
            let Ok((state, status)) = self
                .signal
                .wait_timeout(result, remaining.min(Duration::from_secs(1)))
            else {
                return Outcome::Unavailable;
            };
            drop(state);
            if status.timed_out() && Instant::now() < self.deadline {
                heartbeat()
            }
        }
    }
}
