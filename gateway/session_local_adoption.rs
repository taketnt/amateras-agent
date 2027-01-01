//! Reconcile compression before restoring a local session, fenced by the observed receipt.
use crate::persistence::{
    authority::bindings::{BindingResult, SessionBindingRepository},
    core::{errors::AuthorityRefusal, fences::AuthorityEpoch, identity::SessionId},
};
use std::{collections::HashSet, sync::Mutex};

pub fn adopt_before_restore(
    store: &dyn SessionBindingRepository,
    epoch: AuthorityEpoch,
    profile: &str,
    sid: &SessionId,
) -> BindingResult<bool> {
    let receipt = store.receipt(sid)?;
    if receipt.profile_id != profile || receipt.session_id != *sid {
        return Err(AuthorityRefusal::new("profile_mismatch").into());
    }
    if store.compression_adoptable(&receipt)? {
        store.adopt_untracked_compression(epoch, sid, &receipt)?;
        let latest = store.receipt(sid)?;
        if latest.profile_id != profile
            || latest.principal_id != receipt.principal_id
            || latest.request_id != receipt.request_id
            || store.compression_adoptable(&latest)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn adopt_local_compressions(
    store: &dyn SessionBindingRepository,
    epoch: AuthorityEpoch,
    profile: &str,
) -> BindingResult<Vec<(SessionId, BindingResult<bool>)>> {
    Ok(store
        .local_session_ids()?
        .into_iter()
        .map(|sid| {
            let result = adopt_before_restore(store, epoch, profile, &sid);
            (sid, result)
        })
        .collect())
}

#[derive(Default)]
pub struct Adoptions(Mutex<HashSet<SessionId>>);
struct Pending<'a>(&'a Adoptions, &'a SessionId);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0
             .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.1);
    }
}

impl Adoptions {
    pub fn adopt_then_publish(
        &self,
        store: &dyn SessionBindingRepository,
        epoch: AuthorityEpoch,
        profile: &str,
        sid: &SessionId,
        retiring: impl FnOnce() -> bool,
        publish: impl FnOnce(&SessionId) -> BindingResult<()>,
    ) -> BindingResult<bool> {
        if !self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(sid.clone())
        {
            return Ok(false);
        }
        let _pending = Pending(self, sid);
        if !adopt_before_restore(store, epoch, profile, sid)? || retiring() {
            return Ok(false);
        }
        publish(sid)?;
        Ok(true)
    }
}

crate::native::inputs::required! {
    Receipt {
        entry,
        policy,
        principal_id,
        profile_id,
        request_id,
        route,
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Receipt {
        legacy_session_id,
    }
}
