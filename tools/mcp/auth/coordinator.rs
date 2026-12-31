//! An explicit, local login binds a single issuer to the configured MCP resource.
use super::{
    flows::DashboardOAuthFlow,
    storage::{resource_key, TokenBindings},
};
use std::time::Duration;
pub fn validate_issuer(issuer: &str) -> Result<(), &'static str> {
    if issuer != issuer.trim() || !issuer.starts_with("https://") {
        return Err("HTTPS issuer required");
    }
    resource_key(issuer)?;
    Ok(())
}
pub fn enforce_refresh_token_issuer(
    bindings: &TokenBindings,
    server: &str,
    resource: &str,
    issuer: &str,
) -> Result<(), &'static str> {
    validate_issuer(issuer)?;
    if bindings.configured_client_issuer(server, resource) != Some(issuer) {
        return Err("unbound OAuth issuer");
    }
    Ok(())
}
pub struct StagedSignIn {
    server: String,
    resource: String,
    issuer: String,
    flow: DashboardOAuthFlow,
}
impl StagedSignIn {
    pub fn interactive_login(
        bindings: &TokenBindings,
        server: &str,
        resource: &str,
        issuer: &str,
        flow_id: &str,
        timeout: Duration,
    ) -> Result<Self, &'static str> {
        let resource = resource_key(resource)?;
        if !resource.starts_with("https://") {
            return Err("HTTPS resource required");
        }
        if bindings
            .configured_client_issuer(server, &resource)
            .is_some_and(|v| v != issuer)
        {
            return Err("issuer changed");
        }
        let flow = DashboardOAuthFlow::new(flow_id, server, issuer, timeout)?;
        Ok(Self {
            server: server.into(),
            resource,
            issuer: issuer.into(),
            flow,
        })
    }
    pub fn flow(&mut self) -> &mut DashboardOAuthFlow {
        &mut self.flow
    }
    pub fn adopt_sign_in(mut self, bindings: &mut TokenBindings) -> Result<(), &'static str> {
        self.flow.mark_approved()?;
        bindings.bind_issuer(&self.server, &self.resource, &self.issuer)
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        redirect_uri,
        redirect_host,
        timeout => 300,
        flow => "browser",
        client_id,
        client_secret,
    }
}
