//! Only resume a committed human conversation under the same profile.
//! Plugin-supplied content never becomes a gateway control or a user credential.
use super::{
    authz_mixin::{AdapterGrants, Authorization, Principal},
    bot_loop_guard::BotLoopGuard,
    run_adapters::AdapterLifecycle,
    run_adapters_recovery::AdapterKey,
    session_authorities::SessionAuthorities,
    session_contract::{AdmissionReceipt, AuthorityRefusal, SessionResult},
    session_envelope::{check_native_route, NativeHost},
    session_ingress::NativeLane,
    session_unattended_unknown::{is_chat_message, is_unattended},
};
use crate::{
    persistence::authority::admissions::{
        raise_gate, AdmissionRecord, AdmissionRepository, AdmissionStatus,
    },
    session_keys::profile_from_session_key,
};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub fn plugin_admission(row: &AdmissionRecord) -> bool {
    row.principal_id.starts_with("automation:")
        && row.request_id.starts_with('[')
        && serde_json::from_str::<Value>(&row.request_id).is_ok_and(|v| v[0] == "plugin")
}
#[derive(Clone, Default)]
pub struct BackgroundWait(Arc<AtomicBool>);
impl BackgroundWait {
    pub fn wake_background_wait(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub fn ends_wait(&self, draining: bool, retiring: bool) -> bool {
        draining || retiring || self.0.load(Ordering::Acquire)
    }
    pub fn wake_if_person_queued(&self, repo: &impl AdmissionRepository, sid: &str) {
        match repo.list(sid, true) {
            Ok(rows)
                if !rows
                    .iter()
                    .any(|row| row.status == AdmissionStatus::Queued && !is_unattended(row)) => {}
            _ => self.wake_background_wait(),
        }
    }
}
#[derive(Default)]
pub struct PluginWaits {
    waiting: std::collections::HashMap<String, BackgroundWait>,
}
impl PluginWaits {
    pub fn admission_turn_scope(
        &mut self,
        repo: &impl AdmissionRepository,
        row: &AdmissionRecord,
    ) -> Option<BackgroundWait> {
        if !plugin_admission(row) {
            return None;
        }
        let wait = BackgroundWait::default();
        if let Some(old) = self
            .waiting
            .insert(row.target_session_id.clone(), wait.clone())
        {
            old.wake_background_wait()
        }
        wait.wake_if_person_queued(repo, &row.target_session_id);
        Some(wait)
    }
    pub fn person_input_joined_turn(&self, sid: &str) {
        if let Some(wait) = self.waiting.get(sid) {
            wait.wake_background_wait()
        }
    }
    pub fn finish(&mut self, sid: &str, wait: &BackgroundWait) {
        if self
            .waiting
            .get(sid)
            .is_some_and(|old| Arc::ptr_eq(&old.0, &wait.0))
        {
            self.waiting.remove(sid);
        }
    }
}
/// The trusted registry supplies the identity and home. The supervisor supplies
/// a per-message nonce, kept unchanged across retries of that same message.
pub struct Injection<'a> {
    pub plugin_id: &'a str,
    pub home: &'a Path,
    pub session_key: &'a str,
    pub content: &'a str,
    pub nonce: &'a str,
}
fn denied() -> AuthorityRefusal {
    AuthorityRefusal::new("permission_denied")
}
/// The automation sink must check the same epoch, approval gate, route and
/// plugin grant in its admission transaction. Never emulate a human submission.
pub trait AutomationSink {
    fn authorize_plugin(&self, home: &Path, plugin: &str, session: &str) -> SessionResult<()>;
    fn admit_automation(
        &mut self,
        epoch: i64,
        request: &str,
        event: Value,
    ) -> SessionResult<AdmissionReceipt>;
}
impl Injection<'_> {
    pub fn admit<T, R: AdmissionRepository, H: NativeHost>(
        &self,
        lane: &NativeLane<'_, R, H>,
        owners: &SessionAuthorities<T>,
        retiring: impl Fn(&T) -> bool,
        adapters: &AdapterLifecycle,
        (auth, guard, now): (&Authorization<'_>, &BotLoopGuard, f64),
        sink: &mut impl AutomationSink,
    ) -> SessionResult<AdmissionReceipt> {
        let sid = &lane.target.session_id;
        let profile = &lane.target.profile_id;
        let id = auth.identity;
        if self.plugin_id.trim().is_empty()
            || self.plugin_id.trim() != self.plugin_id
            || self.plugin_id.chars().any(char::is_control)
            || self.content.trim().is_empty()
            || self.content.trim_start().starts_with('/')
            || self.nonce.len() != 32
            || !self.nonce.bytes().all(|b| b.is_ascii_hexdigit())
            || self.session_key.is_empty()
            || lane.epoch <= 0
            || !lane.actor.subject.starts_with("automation:")
            || self.home != id.runtime_home
            || self.home != id.authorization_home
            || profile != &id.runtime_profile
            || profile != &id.transport_profile
            || (owners.multiplexed
                && profile_from_session_key(self.session_key) != Some(profile.as_str()))
        {
            return Err(denied());
        }
        lane.actor.require(lane.target, "session:submit")?;
        raise_gate(lane.gate)?;
        sink.authorize_plugin(self.home, self.plugin_id, sid)?;
        if !owners.local_bots(retiring).iter().any(|p| {
            p.home == self.home && p.name == *profile && !p.retiring && p.problem.is_none()
        }) {
            return Err(denied());
        }
        let key = AdapterKey::new(profile, auth.platform).map_err(|_| denied())?;
        if !adapters.is_live(&key) {
            return Err(denied());
        }
        let rows = lane
            .repo
            .list(sid, false)
            .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
        let latest = rows
            .iter()
            .filter(|r| r.target_session_id == *sid && is_chat_message(r) && !is_unattended(r))
            .max_by_key(|r| r.seq)
            .ok_or_else(denied)?;
        let (mut source, route) = check_native_route(
            lane.host,
            &Value::Object(latest.payload.clone()),
            sid,
            lane.available_source,
            lane.adapter,
        )?;
        if route != self.session_key
            || source["platform"] != auth.platform
            || source["is_bot"] == true
            || source["delivered_via_upstream_relay"] == true
        {
            return Err(denied());
        }
        let principal = Principal {
            user_id: source["user_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(denied)?,
            chat_id: source["chat_id"].as_str().ok_or_else(denied)?,
            chat_type: source["chat_type"].as_str().unwrap_or(""),
            is_bot: false,
            mentioned: false,
        };
        if !auth.is_user_authorized(&principal, &AdapterGrants::default(), guard, now) {
            return Err(denied());
        }
        source["role_authorized"] = json!(false);
        let request = json!(["plugin", self.plugin_id, self.session_key, self.nonce]).to_string();
        let event = json!({"text":self.content,"source":source,"message_type":"text","internal":true,
          "allow_gateway_control":false,"message_id":request,
          "metadata":{"gateway_session_key":self.session_key,"gateway_session_id":sid,"amateras_plugin_id":self.plugin_id}});
        sink.admit_automation(lane.epoch, &request, event)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        principal_id,
        request_id,
    }
}

crate::native::inputs::required! {
    Row {
        status,
    }
}

crate::native::inputs::edits! {
    Fields {
        pop_profile remove ["profile"] => null,
    }
}
