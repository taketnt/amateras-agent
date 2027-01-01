use super::turn_facade_lease::{
    admit_durable_turn_lease, carry_unadmitted_user_message, Authority, DurableTurnLease,
    LeaseControl, LeaseError,
};
use serde_json::Value;
use std::sync::{Arc, Weak};

pub struct Conversation {
    pub session_id: String,
    pub task_id: String,
    /// Must be process- and turn-unique, even when task_id is reused.
    pub holder: String,
    pub origin: String,
    pub platform: String,
    pub input: Value,
    pub options: Value,
    pub history: Vec<Value>,
    pub adoption: Option<Vec<Value>>,
}
pub trait TurnHost {
    type Error: From<LeaseError>;
    fn require_local_home(&self) -> Result<(), Self::Error>;
    fn authority(&self) -> Option<Arc<dyn Authority>>;
    fn cancel_background_review(&mut self);
    fn turn_started(&mut self, request: &Conversation);
    fn bind_scopes(&mut self, request: &Conversation) -> Result<(), Self::Error>;
    /// Schedule periodic refresh and any watchdog. Must unwind partial setup on failure.
    fn start_timers(&mut self, control: Weak<LeaseControl>) -> Result<(), Self::Error>;
    fn cancel_and_join_timers(&mut self);
    fn run(
        &mut self,
        request: &mut Conversation,
        lease: Option<&LeaseControl>,
    ) -> Result<Value, Self::Error>;
    fn finish_scopes(&mut self, holder: &str, outcome: &str);
    fn reset_activity(&mut self, admitted: bool);
    fn turn_finished(&mut self);
}
struct Scope<'a, H: TurnHost> {
    host: &'a mut H,
    holder: String,
    lease: Option<DurableTurnLease>,
    admitted: bool,
    bound: bool,
    outcome: &'static str,
}
impl<H: TurnHost> Drop for Scope<'_, H> {
    fn drop(&mut self) {
        if let Some(lease) = &self.lease {
            lease.control().stop_refresher();
        }
        if self.bound {
            self.host.finish_scopes(&self.holder, self.outcome);
        }
        if self.lease.is_some() {
            self.host.cancel_and_join_timers();
        }
        self.host.reset_activity(self.admitted);
        drop(self.lease.take());
        self.host.turn_finished();
    }
}
pub fn run_conversation<H: TurnHost>(
    host: &mut H,
    mut request: Conversation,
) -> Result<Value, H::Error> {
    host.require_local_home()?;
    host.cancel_background_review();
    host.turn_started(&request);
    let mut scope = Scope {
        host,
        holder: request.holder.clone(),
        lease: None,
        admitted: false,
        bound: false,
        outcome: "failed",
    };
    let admission = admit_durable_turn_lease(
        scope.host.authority(),
        &request.session_id,
        &request.holder,
        std::mem::take(&mut request.history),
        request.adoption.take().as_deref(),
    )?;
    if let Some(mut early) = admission.early_result {
        let input = if admission.input_already_stored {
            &Value::Null
        } else {
            &request.input
        };
        carry_unadmitted_user_message(&mut early, input, &request.options);
        scope.outcome = if early["interrupted"] == true {
            "cancelled"
        } else {
            "timed_out"
        };
        return Ok(early);
    }
    request.session_id = admission.session_id;
    request.history = admission.history;
    scope.lease = admission.lease;
    scope.admitted = true;
    scope.bound = true;
    scope.host.bind_scopes(&request)?;
    if let Some(lease) = &scope.lease {
        scope.host.start_timers(lease.start()?)?;
    }
    let control = scope.lease.as_ref().map(DurableTurnLease::control);
    if control.is_some_and(|c| !c.is_turn_active()) {
        return Err(LeaseError::Lost.into());
    }
    let result = scope.host.run(&mut request, control)?;
    if control.is_some_and(|c| !c.is_turn_active()) && result["interrupted"] != true {
        return Err(LeaseError::Lost.into());
    }
    scope.outcome = if result["interrupted"] == true {
        "cancelled"
    } else if result["failed"] == true {
        "failed"
    } else {
        "completed"
    };
    Ok(result)
}
pub fn chat<H: TurnHost>(host: &mut H, request: Conversation) -> Result<String, H::Error> {
    Ok(run_conversation(host, request)?["final_response"]
        .as_str()
        .unwrap_or_default()
        .to_owned())
}

crate::native::inputs::required! {
    TaskContext {
        platform,
        session_id,
    }
}

crate::native::inputs::assign! {
    RelayTurnKwargs {
        set_metadata ["metadata"],
    }
}
