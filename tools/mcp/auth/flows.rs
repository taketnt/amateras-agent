//! Host-driven interactive sign-in. This state machine never opens a browser or receives tokens.
use serde_json::{json, Value};
use std::time::{Duration, Instant};
pub fn login_connect_timeout(config: &Value) -> f64 {
    let seconds = |v: &Value, default: f64| {
        v.as_f64()
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
            .max(0.0)
    };
    seconds(&config["connect_timeout"], 0.0).max(seconds(&config["oauth"]["timeout"], 300.0) + 15.0)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Starting,
    AuthorizationRequired,
    Exchanging,
    Approved,
    Cancelled,
    Error,
}
pub struct DashboardOAuthFlow {
    flow_id: String,
    server: String,
    issuer: String,
    expected_state: Option<String>,
    deadline: Instant,
    status: Status,
}
impl DashboardOAuthFlow {
    pub fn new(
        flow_id: &str,
        server: &str,
        issuer: &str,
        timeout: Duration,
    ) -> Result<Self, &'static str> {
        if flow_id.trim().is_empty() || server.trim().is_empty() || timeout.is_zero() {
            return Err("invalid OAuth flow");
        }
        super::coordinator::validate_issuer(issuer)?;
        Ok(Self {
            flow_id: flow_id.into(),
            server: server.into(),
            issuer: issuer.into(),
            expected_state: None,
            deadline: Instant::now()
                .checked_add(timeout)
                .ok_or("invalid timeout")?,
            status: Status::Starting,
        })
    }
    fn require(&mut self, status: Status) -> Result<(), &'static str> {
        if self.status != status {
            return Err("unexpected OAuth phase");
        }
        if Instant::now() >= self.deadline {
            self.mark_error();
            return Err("OAuth flow expired");
        }
        Ok(())
    }
    pub fn publish_authorization(&mut self, state: &str) -> Result<(), &'static str> {
        self.require(Status::Starting)?;
        if state.trim().is_empty() {
            return Err("missing authorization state");
        }
        self.expected_state = Some(state.into());
        self.status = Status::AuthorizationRequired;
        Ok(())
    }
    pub fn deliver_callback(&mut self, state: &str, issuer: &str) -> Result<(), &'static str> {
        self.require(Status::AuthorizationRequired)?;
        if self.expected_state.as_deref() != Some(state) || issuer != self.issuer {
            return Err("OAuth callback mismatch");
        }
        self.expected_state = None;
        self.status = Status::Exchanging;
        Ok(())
    }
    pub fn mark_approved(&mut self) -> Result<(), &'static str> {
        self.require(Status::Exchanging)?;
        self.status = Status::Approved;
        Ok(())
    }
    pub fn cancel(&mut self) {
        if !self.done() {
            self.expected_state = None;
            self.status = Status::Cancelled;
        }
    }
    pub fn mark_error(&mut self) {
        if !self.done() {
            self.expected_state = None;
            self.status = Status::Error;
        }
    }
    pub fn done(&self) -> bool {
        matches!(
            self.status,
            Status::Approved | Status::Cancelled | Status::Error
        )
    }
    pub fn snapshot(&self) -> Value {
        let state = match self.status {
            Status::Starting => "starting",
            Status::AuthorizationRequired => "authorization_required",
            Status::Exchanging => "exchanging",
            Status::Approved => "approved",
            Status::Cancelled => "cancelled",
            Status::Error => "error",
        };
        json!({"flow_id":self.flow_id,"server_name":self.server,"status":state})
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("DISPLAY", InputType::Text, None),
        Input::new("SSH_CLIENT", InputType::Text, None),
        Input::new("SSH_TTY", InputType::Text, None),
        Input::new("WAYLAND_DISPLAY", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Cfg {
        client_metadata_url,
        cimd,
        client_id,
        client_secret,
        token_endpoint_auth_method,
        redirect_uri,
        redirect_host,
        user_agent,
        scope,
        application_type => "native",
        timeout => 300,
    }
    Config {
        oauth,
        connect_timeout,
    }
    OauthCfg {
        timeout,
    }
}

crate::native::failure::named! {
    OAuthNonInteractiveError: ["RuntimeError", "Exception"],
}
