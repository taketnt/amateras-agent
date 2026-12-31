//! Preserve replay only across reconnects from the same runtime, profile and subject.
use super::{
    connection_capabilities::Declaration, event_replay::Replay, server_requests::Requests,
    session_registry::Subscriptions, ws_legacy_fallback::interactive,
};
use crate::gateway::{
    runtime_bootstrap::Grant,
    session_controls::{denied, invalid, AuthorityConnection, ControlResult},
};
use serde_json::{json, Value};
pub struct Transport {
    pub(super) actor: AuthorityConnection,
    pub(super) description: Value,
    pub(super) declaration: Declaration,
    pub(super) subscriptions: Subscriptions,
    pub(super) replay: Replay,
    pub(super) requests: Requests,
}
impl Transport {
    pub fn new(
        grant: Grant,
        epoch: &str,
        authority_epoch: u64,
        session_create: Value,
    ) -> ControlResult<Self> {
        let actor = identity(&grant)?;
        let description = json!({"instance_id":grant.instance_id,"profile_id":grant.profile_id,"authority_epoch":authority_epoch,"capabilities":[],"session_create":session_create});
        super::contracts::registry::v1("runtime.describe")
            .ok_or_else(invalid)?
            .check_output(&description)
            .map_err(|_| invalid())?;
        Ok(Self {
            actor,
            description,
            declaration: Declaration::default(),
            subscriptions: Subscriptions::default(),
            replay: Replay::new(epoch).map_err(|_| invalid())?,
            requests: Requests::default(),
        })
    }
    /// Protocol features are supplied by the runtime. They are distinct
    /// from the ticket's authorization scopes and never confer privileges.
    pub fn advertise(&mut self, features: &[&str]) -> ControlResult<()> {
        if features
            .iter()
            .any(|f| f.trim().is_empty() || f.len() > 128)
            || features.len() > 128
        {
            return Err(invalid());
        }
        self.description["capabilities"] = json!(features);
        Ok(())
    }
    pub fn reconnect(&mut self, grant: Grant) -> ControlResult<()> {
        let actor = identity(&grant)?;
        if self.description["instance_id"] != grant.instance_id
            || self.actor.profile() != actor.profile()
            || self.actor.subject() != actor.subject()
            || self.actor.host_scoped() != actor.host_scoped()
        {
            return Err(denied());
        }
        self.close();
        self.actor = actor;
        Ok(())
    }
    pub fn draining(&mut self, enabled: bool) {
        self.actor.draining = enabled
    }
    pub fn close(&mut self) {
        self.actor.close();
        self.declaration = Declaration::default();
        self.subscriptions.clear();
        self.requests.clear();
    }
    pub fn ready(&self) -> Value {
        json!({"jsonrpc":"2.0","method":"event","params":{"type":"gateway.ready","payload":{"skin":{},"change_events":false,"replay_epoch":self.replay.epoch(),"session_authority":true,"replay_paging":true}}})
    }
}
fn identity(grant: &Grant) -> ControlResult<AuthorityConnection> {
    if grant.purpose != "interactive" {
        return Err(denied());
    }
    let actor = AuthorityConnection::new(
        &grant.profile_id,
        &grant.instance_id,
        &json!({"user_id":grant.subject,"capabilities":grant.capabilities,"profile_scope":grant.scope}),
        false,
    )?;
    if !interactive(&actor) {
        return Err(denied());
    }
    Ok(actor)
}
