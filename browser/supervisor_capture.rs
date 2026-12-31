//! A capture expires on replacement, detach or top-document navigation.
use super::supervisor::SupervisorRegistry;
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::json;
use std::{sync::Arc, time::Instant};
pub struct CapturedCdp {
    identity: Arc<()>,
    task: String,
    page: String,
    document: u64,
}
pub fn capture(tasks: &SupervisorRegistry, task: &str) -> Option<CapturedCdp> {
    let s = tasks.get(task)?;
    let page = s.session()?;
    Some(CapturedCdp {
        identity: s.identity.clone(),
        task: task.into(),
        page: page.into(),
        document: s.frames.document(page),
    })
}
impl CapturedCdp {
    pub fn is_valid(&self, tasks: &SupervisorRegistry) -> bool {
        tasks.get(&self.task).is_some_and(|s| {
            Arc::ptr_eq(&self.identity, &s.identity)
                && s.session() == Some(self.page.as_str())
                && s.frames.document(&self.page) == self.document
        })
    }
    pub fn respond(
        &self,
        tasks: &mut SupervisorRegistry,
        (id, accept): (&str, bool),
        deadline: Instant,
        (gate, ctx): (&mut ScopedGate, &ApprovalContext),
        send: impl FnOnce(&str, bool) -> bool,
        now: u64,
    ) -> Result<(), &'static str> {
        let valid = |tasks: &SupervisorRegistry| self.is_valid(tasks) && Instant::now() < deadline;
        if !valid(tasks) {
            return Err("stale browser capture");
        }
        let session = tasks
            .get(&self.task)
            .and_then(|s| s.dialogs.session_of(id))
            .ok_or("no pending dialog")?;
        gate.authorize(
            ctx,
            "browser_dialog",
            &json!({"task":self.task,"page":self.page,
            "document":self.document,"session":session,"dialog":id,"accept":accept}),
        )?;
        if !valid(tasks) {
            return Err("stale browser capture");
        }
        if !send(session, accept) {
            return Err("unconfirmed dialog outcome");
        }
        let s = tasks.get_mut(&self.task).ok_or("browser detached")?;
        if !s.dialogs.retire(id, "agent", now) {
            return Err("dialog expired");
        }
        Ok(())
    }
}

crate::native::failure::named! {
    CapturedCDPInvalid: ["RuntimeError", "Exception"],
}
