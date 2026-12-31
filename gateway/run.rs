//! Coordinate gateway startup, message intake and shutdown for an authenticated host.
use super::{
    platform_env::PublicEnv,
    run_inbound::{handle_message, Admission, Intake},
    run_mcp_startup::DiscoveryQueue,
    run_runtime::Runtime,
    run_runtime_init::{init_lifecycle_state, init_runtime_settings, Lifecycle, RuntimeSettings},
    run_runtime_listener::{start_gateway_runtime_api, Listener},
    run_shutdown::{stop_impl, Teardown},
    run_startup::Startup,
    session_state::SessionState,
};
use serde_json::{json, Value};
use std::{collections::HashSet, io, path::Path, time::Duration};
pub struct GatewayRunner<T> {
    pub settings: RuntimeSettings,
    pub lifecycle: Lifecycle,
    pub runtime: Runtime<T>,
    pub startup: Startup,
    pub discovery: DiscoveryQueue,
    pub listener: Option<Listener>,
    pub running_agents: HashSet<String>,
}
impl<T> GatewayRunner<T> {
    pub fn new(
        home: &Path,
        config: &Value,
        env: &PublicEnv,
        timing_defaults: (f64, f64),
    ) -> io::Result<Self> {
        let home = home.canonicalize()?;
        let settings = init_runtime_settings(&home, config, env, timing_defaults);
        Ok(Self {
            settings,
            lifecycle: init_lifecycle_state(config),
            runtime: Runtime::new(home, config["multiplex_profiles"] == true),
            startup: Startup::default(),
            discovery: DiscoveryQueue::default(),
            listener: None,
            running_agents: HashSet::new(),
        })
    }
    pub fn start_private_api(&mut self, config: &Value) -> io::Result<bool> {
        if self.lifecycle.shutdown.startup_should_abort() {
            return Ok(false);
        }
        if self.listener.is_some() {
            return Ok(true);
        }
        let Some(listener) = start_gateway_runtime_api(
            config,
            None,
            false,
            Duration::ZERO,
            || self.lifecycle.shutdown,
            |_| {},
        )?
        else {
            return Ok(false);
        };
        self.runtime.descriptor["api_origin"] = json!(listener.api.api_origin);
        self.listener = Some(listener);
        Ok(true)
    }
    pub fn handle_inbound(
        &mut self,
        event: &mut Value,
        state: &SessionState,
        admission: &Admission,
        hooks: &[Value],
    ) -> Intake {
        let result = handle_message(event, state, admission, hooks);
        if result == Intake::StartupQueue {
            self.startup.queue_startup_restore_event(event.clone())
        }
        result
    }
    pub fn running_agent_count(&self) -> usize {
        self.running_agents.len()
    }
    pub fn status_action_label(&self) -> &'static str {
        if self.lifecycle.shutdown.restart {
            "restart"
        } else {
            "shutdown"
        }
    }
    pub fn update_runtime_status(
        &self,
        state: &str,
        active_agents: usize,
        describe: impl FnOnce() -> Vec<Value>,
    ) -> Value {
        json!({"gateway_state":state,"exit_reason":self.lifecycle.exit_reason,"restart_requested":self.lifecycle.shutdown.restart,"active_agents":active_agents,"active_work":(state=="draining").then(describe)})
    }
    pub fn stop<H: Teardown>(&mut self, host: &mut H, timeout: Duration) -> Result<(), H::Error> {
        self.runtime.descriptor["state"] = json!("draining");
        stop_impl(
            host,
            &mut self.lifecycle.shutdown,
            &self.lifecycle.naps,
            timeout,
        )?;
        self.lifecycle.guards.watchdog.take();
        self.listener.take();
        self.lifecycle.running = false;
        self.runtime.descriptor["state"] = json!("stopped");
        Ok(())
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new(
            "AMATERAS_GATEWAY_PLATFORM_CONNECT_TIMEOUT",
            InputType::Number,
            None,
        ),
        Input::new("AMATERAS_MAX_ITERATIONS", InputType::Text, None),
        Input::new("GATEWAY_ALLOW_ALL_USERS", InputType::Flag, None),
        Input::new("TERMINAL_CWD", InputType::Text, None),
        Input::new("TERMINAL_DOCKER_VOLUMES", InputType::Text, None),
        Input::new("TERMINAL_ENV", InputType::Text, None),
        Input::new("VIRTUAL_ENV", InputType::Text, None),
    ]
};
