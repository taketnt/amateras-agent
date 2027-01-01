use super::{launcher::BrowserApproval, launcher_holders::Process};
use serde_json::json;
use std::time::{Duration, Instant};
pub const CONFIRMED_TTL: Duration = Duration::from_secs(30);
pub fn shared_key(environment: u64, profile: &str) -> String {
    format!("sandbox:{environment:x}:{profile}")
}
pub struct SandboxSession {
    owner: Process,
    environment: u64,
    port: u16,
    path: String,
    failures: u64,
    confirmed: Instant,
}
impl SandboxSession {
    pub fn from_owned_record(
        owner: Process,
        environment: u64,
        file: &str,
        failures: u64,
        now: Instant,
    ) -> Option<Self> {
        if !owner.valid() || environment == 0 {
            return None;
        }
        let (port, path) = super::launcher::read_devtools_file(file)?;
        Some(Self {
            owner,
            environment,
            port,
            path,
            failures,
            confirmed: now,
        })
    }
    pub fn recently_confirmed(&self, environment: u64, failures: u64, now: Instant) -> bool {
        environment == self.environment
            && failures == self.failures
            && now
                .checked_duration_since(self.confirmed)
                .is_some_and(|d| d < CONFIRMED_TTL)
    }
    pub fn confirm(
        &mut self,
        environment: u64,
        current: &Process,
        file: &str,
        failures: u64,
        now: Instant,
    ) -> bool {
        if self.environment != environment
            || self.owner != *current
            || super::launcher::read_devtools_file(file) != Some((self.port, self.path.clone()))
        {
            return false;
        }
        self.failures = failures;
        self.confirmed = now;
        true
    }
    pub fn stop(
        &self,
        approval: &mut BrowserApproval<'_>,
        task: &str,
        current: impl FnOnce(u64) -> Option<Process>,
        host: impl FnOnce(u64, &Process) -> bool,
    ) -> Result<(), &'static str> {
        if task.trim().is_empty() {
            return Err("missing task");
        }
        approval.gate.authorize(
            approval.ctx,
            "browser_stop",
            &json!({"task":task,"environment":self.environment,
            "pid":self.owner.pid,"start_time":self.owner.started,"ns":self.owner.namespace}),
        )?;
        if current(self.environment).as_ref() != Some(&self.owner) {
            return Err("browser ownership changed");
        }
        if !host(self.environment, &self.owner) {
            return Err("sandbox stop unconfirmed");
        }
        Ok(())
    }
}

pub const LAUNCH_TIMEOUT_S: f64 = 60.0;
pub const CONFIRMED_TTL_S: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    SessionInfo {
        cdp_url || "",
    }
}

crate::native::inputs::required! {
    Info {
        cdp_url,
        session_name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Published {
        display ["DISPLAY"],
    }
    SessionInfo {
        launcher_key || "",
    }
}

crate::native::inputs::checks! {
    Published {
        has_display ["DISPLAY"] truthy,
    }
}
