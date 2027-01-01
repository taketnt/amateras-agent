//! End interrupted turns and preserve a pending redirect for retry.
use super::{
    interrupt_control::{InterruptControl, TurnEndSettlement},
    message_sanitization::close_interrupted_tool_sequence,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub const COMPRESSION_RETRY_PAUSE_S: f64 = 2.;
pub trait ExitHost {
    fn diagnostic(&mut self, _text: &str) {}
    fn drop_trailing_scaffolding(&mut self, messages: &mut Vec<Value>);
    fn flush_pending_usage(&mut self) {}
    fn persist(&mut self, messages: &[Value], history: &Value) -> Result<(), String>;
    fn close_on_user_stop(&mut self) {}
    fn note_delay(&mut self, _elapsed: Duration) {}
    fn resolve_stopped(&mut self) {}
    fn activity(&mut self, _text: &str) {}
}
#[derive(Default)]
pub struct RetryState {
    pub restart_with_redirected_messages: bool,
    pub restart_with_compressed_messages: bool,
}
pub struct TurnExit<'a> {
    pub control: &'a InterruptControl,
    pub host: &'a mut dyn ExitHost,
    pub messages: &'a mut Vec<Value>,
    pub history: &'a Value,
    pub api_calls: usize,
}
impl TurnExit<'_> {
    pub fn settle_turn_end(&mut self) -> TurnEndSettlement {
        let settled = self.control.settle_turn_end_steer();
        if settled.user_stop {
            self.host.close_on_user_stop();
        }
        settled
    }
    pub fn abort_turn_on_interrupt(
        &mut self,
        abort_message: &str,
        interrupt_text: &str,
    ) -> Result<Value, String> {
        self.host.diagnostic(abort_message);
        self.host.drop_trailing_scaffolding(self.messages);
        self.control.take_back_undispatched_steers(self.messages);
        close_interrupted_tool_sequence(self.messages, Some(interrupt_text), true);
        self.host.flush_pending_usage();
        self.host.persist(self.messages, self.history)?;
        let mut result = json!({"final_response":interrupt_text,"messages":self.messages,"api_calls":self.api_calls,
            "completed":false,"interrupted":true});
        if let Some(text) = self.settle_turn_end().leftover {
            result["pending_steer"] = text.into();
        }
        Ok(result)
    }
    pub fn end_turn_on_interrupt(
        &mut self,
        retry: Option<&mut RetryState>,
        abort_message: &str,
        interrupt_text: &str,
    ) -> Result<Option<Value>, String> {
        if let Some(state) = retry {
            if self.control.clear_interrupt(true, false) {
                self.host.flush_pending_usage();
                state.restart_with_redirected_messages = true;
                return Ok(None);
            }
        }
        self.abort_turn_on_interrupt(abort_message, interrupt_text)
            .map(Some)
    }
    pub fn end_turn_on_compression_interrupt(
        &mut self,
        retry: Option<&mut RetryState>,
    ) -> Result<Option<Value>, String> {
        self.end_turn_on_interrupt(
            retry,
            "Interrupt detected while reducing an oversized request, aborting.",
            "Operation interrupted: reducing the request after the provider rejected its size.",
        )
    }
    pub fn interruptible_backoff_sleep(
        &mut self,
        wait: Duration,
        retry: Option<&mut RetryState>,
        abort_message: &str,
        interrupt_text: &str,
        label: &str,
    ) -> Result<Option<Value>, String> {
        let start = Instant::now();
        let mut slices = 0usize;
        loop {
            if self.control.is_interrupt_requested() {
                self.host.note_delay(start.elapsed());
                let result = self.end_turn_on_interrupt(retry, abort_message, interrupt_text)?;
                if result.is_some() {
                    self.host.resolve_stopped();
                }
                return Ok(result);
            }
            let remaining = wait.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                self.host.note_delay(start.elapsed());
                return Ok(None);
            }
            std::thread::sleep(remaining.min(Duration::from_millis(200)));
            slices += 1;
            if slices == 150 {
                self.host.activity(&format!(
                    "{label}, {}s remaining",
                    wait.saturating_sub(start.elapsed()).as_secs()
                ));
                slices = 0;
            }
        }
    }
    pub fn restart_after_compression(
        &mut self,
        retry: &mut RetryState,
    ) -> Result<Option<Value>, String> {
        let result = self.interruptible_backoff_sleep(
            Duration::from_secs_f64(COMPRESSION_RETRY_PAUSE_S),
            Some(&mut *retry),
            "Interrupt detected during compression retry pause, aborting.",
            "Operation interrupted: waiting to retry after context compression.",
            "Waiting to retry after context compression",
        )?;
        if result.is_none() && !retry.restart_with_redirected_messages {
            retry.restart_with_compressed_messages = true;
        }
        Ok(result)
    }
}

pub const SLEEP_SLICE_S: f64 = 0.2;

crate::native::inputs::assign! {
    Result {
        set_pending_steer ["pending_steer"],
    }
}
