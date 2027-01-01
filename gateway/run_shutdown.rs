//! Ordered shutdown. The host performs platform-specific work on its event loop.
use super::{
    restart::GATEWAY_SERVICE_RESTART_EXIT_CODE,
    run_common::{ShutdownState, WatcherNaps},
};
use std::time::Duration;
pub fn resolve_gateway_exit_verdict(
    state: ShutdownState,
    failure: bool,
    code: Option<i32>,
    signal: bool,
) -> Result<bool, i32> {
    if failure {
        return Ok(false);
    }
    if let Some(n) = code {
        return Err(n);
    }
    if signal && !state.restart {
        return Ok(false);
    }
    if state.service {
        return Err(GATEWAY_SERVICE_RESTART_EXIT_CODE);
    }
    Ok(true)
}
#[derive(Default)]
pub struct ActiveWork {
    pub agents: usize,
    pub managed: usize,
    pub api: usize,
    pub deferred: usize,
    pub wedged: usize,
    pub delegations: usize,
    pub awaitable_cron: usize,
}
impl ActiveWork {
    pub fn awaitable_work_count(&self) -> usize {
        self.agents
            .saturating_add(self.managed)
            .saturating_add(self.api)
            .saturating_add(self.deferred)
            .saturating_sub(self.wedged)
            .saturating_add(self.delegations)
            .saturating_add(self.awaitable_cron)
    }
}
pub trait Teardown {
    type Error;
    fn begin(&mut self) -> Result<(), Self::Error>;
    fn drain(&mut self, timeout: Duration) -> Result<bool, Self::Error>;
    fn interrupt_remaining(&mut self) -> Result<(), Self::Error>;
    fn settle_runtime(&mut self) -> Result<(), Self::Error>;
    fn finalize_agents_and_adapters(&mut self) -> Result<(), Self::Error>;
    fn release_runtime(&mut self) -> Result<(), Self::Error>;
    fn close_session_databases(&mut self, timeout: Duration) -> Result<(), Self::Error>;
    fn persist_exit_state(&mut self) -> Result<(), Self::Error>;
}
pub fn stop_impl<T: Teardown>(
    host: &mut T,
    state: &mut ShutdownState,
    naps: &WatcherNaps,
    timeout: Duration,
) -> Result<(), T::Error> {
    if state.shutdown {
        return Ok(());
    }
    state.stop_task = true;
    state.draining = true;
    naps.wake_sleeping_watchers();
    host.begin()?;
    if !host.drain(timeout)? {
        host.interrupt_remaining()?;
    }
    host.settle_runtime()?;
    host.finalize_agents_and_adapters()?;
    host.release_runtime()?;
    host.close_session_databases(timeout)?;
    host.persist_exit_state()?;
    state.shutdown = true;
    state.stop_task = false;
    Ok(())
}

crate::hermes_cli::config::readers! {
    UserCfg {
        gateway,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        attempts => 0,
        paused,
    }
    Job {
        name,
        restart_safe,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Summary {
        current_tool,
    }
    Target {
        chat_id,
        platform => "",
        thread_id,
    }
}

crate::native::inputs::required! {
    Info {
        pause_reason,
    }
    Job {
        elapsed_s,
        job_id,
    }
    Run {
        restart_safe,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        metadata,
    }
    Stz {
        idle_timeout_minutes,
    }
    UserCfg {
        gateway,
    }
}

crate::native::inputs::edits! {
    Info {
        pop_pause_reason remove ["pause_reason"] => null,
    }
}

crate::native::inputs::assign! {
    Extra {
        set_needs_attention ["needs_attention"],
        set_retrying_since ["retrying_since"],
    }
    Info {
        set_attempts ["attempts"] => 0,
        set_next_retry ["next_retry"],
        set_pause_reason ["pause_reason"],
        set_paused ["paused"],
    }
    Kw {
        set_metadata ["metadata"],
    }
    Unit {
        set_current_tool ["current_tool"],
        set_elapsed_s ["elapsed_s"],
        set_idle_s ["idle_s"],
        set_model ["model"],
    }
}

crate::native::inputs::normalized! {
    Target {
        platform_lower ["platform"] lower true false => "",
    }
}
