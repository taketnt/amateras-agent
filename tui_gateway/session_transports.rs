//! Preserve replay only across reconnects from the same runtime, profile and subject.
use super::method_ctx::Handler;
use super::methods_prompt::{PdfAttachments, PdfError};
use super::{
    connection_capabilities::Declaration, event_replay::Replay, server_requests::Requests,
    session_registry::Subscriptions, ws_legacy_fallback::interactive,
};
use crate::gateway::session_images::{SessionMedia, StreamProbe};
use crate::gateway::session_tui_side::{SideJob, SideQueue};
use crate::gateway::{
    runtime_bootstrap::Grant,
    session_controls::{denied, invalid, AuthorityConnection, ControlResult},
};
use serde_json::{json, Value};
use std::path::Path;
pub struct Transport {
    pub(super) delivered_batches:
        std::collections::HashMap<String, (u64, std::collections::HashSet<String>)>,
    pub(super) pdf: std::collections::HashMap<String, PdfAttachments>,
    pub(super) side: std::collections::HashMap<String, SideQueue>,
    pub(super) media: std::collections::HashMap<String, SessionMedia>,
    pub(super) described: bool,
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
            delivered_batches: Default::default(),
            pdf: Default::default(),
            side: Default::default(),
            media: Default::default(),
            described: false,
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
    /// Enable local capture after the host has established the subscription.
    /// Replacing a live cache would invalidate earlier submission receipts.
    pub fn enable_media(
        &mut self,
        sid: &str,
        cache: &Path,
        probe: StreamProbe,
    ) -> ControlResult<()> {
        self.actor
            .session(&json!({"session_id":sid}), "session:submit")?;
        if self.media.contains_key(sid) {
            return Err(invalid());
        }
        self.media
            .insert(sid.into(), SessionMedia::new(cache, probe)?);
        Ok(())
    }
    pub fn select_media(&mut self, sid: &str, path: &Path, clip: bool) -> ControlResult {
        self.media
            .get_mut(sid)
            .ok_or_else(denied)?
            .select(&self.actor, sid, path, clip)
    }
    pub fn forget_media(&mut self, sid: &str, path: &Path) -> bool {
        self.media.get_mut(sid).is_some_and(|m| m.forget(path))
    }
    pub(super) fn explicit_media(&self) -> bool {
        self.described
            || matches!(
                self.declaration
                    .client
                    .as_ref()
                    .and_then(|v| v["kind"].as_str()),
                Some("desktop" | "webapp" | "tui")
            )
    }
    /// Install a host-authorized PDF renderer after enabling media capture.
    pub fn enable_pdf(&mut self, sid: &str, provider: PdfAttachments) -> ControlResult<()> {
        self.actor
            .session(&json!({"session_id":sid}), "session:submit")?;
        if !self.media.contains_key(sid) || self.pdf.contains_key(sid) {
            return Err(invalid());
        }
        self.pdf.insert(sid.into(), provider);
        Ok(())
    }
    pub fn select_pdf(&mut self, sid: &str, path: &Path) -> Result<(), PdfError> {
        self.actor
            .session(&json!({"session_id":sid}), "session:submit")
            .map_err(|_| PdfError::Permission)?;
        self.pdf
            .get_mut(sid)
            .ok_or(PdfError::Permission)?
            .select(path)
    }
    pub fn forget_pdf(&mut self, sid: &str, path: &Path) -> bool {
        self.pdf.get_mut(sid).is_some_and(|v| v.forget(path))
    }
    pub fn enable_side(&mut self, sid: &str, queue: SideQueue) -> ControlResult<()> {
        self.actor
            .session(&json!({"session_id":sid}), "session:submit")?;
        if self.side.contains_key(sid) {
            return Err(invalid());
        }
        self.side.insert(sid.into(), queue);
        Ok(())
    }
    pub fn side_queue(&mut self, sid: &str) -> Option<&mut SideQueue> {
        self.side.get_mut(sid)
    }
    pub fn take_side(&mut self, host: &impl Handler, sid: &str) -> ControlResult<Option<SideJob>> {
        host.owner(&self.actor, sid)?;
        self.actor
            .session(&json!({"session_id":sid}), "session:submit")?;
        self.side.get_mut(sid).ok_or_else(denied)?.take(&self.actor)
    }
    /// Only the owning host supplies the event sequence and public answer.
    /// Never send runtime error objects or an expanded file prompt as a label.
    pub fn finish_side(
        &mut self,
        host: &impl Handler,
        job: SideJob,
        seq: u64,
        public_text: &str,
    ) -> ControlResult<Option<Value>> {
        if job.cancelled() {
            return Ok(None);
        }
        let sid = job.session().to_owned();
        host.owner(&self.actor, &sid)?;
        let queue = self.side.get_mut(&sid).ok_or_else(denied)?;
        let Some(event) = queue.complete(job, &self.actor, public_text)? else {
            return Ok(None);
        };
        self.publish(
            host,
            &sid,
            seq,
            event["event_type"].as_str().ok_or_else(invalid)?,
            &event["payload"],
        )
        .map(Some)
    }
    pub fn draining(&mut self, enabled: bool) {
        self.actor.draining = enabled
    }
    pub fn close(&mut self) {
        self.delivered_batches.clear();
        self.pdf.clear();
        self.side.clear();
        self.media.clear();
        self.described = false;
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
