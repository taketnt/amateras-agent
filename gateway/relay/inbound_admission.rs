//! One FIFO per authenticated adapter and chat. Different lanes progress independently.
use super::{
    adapter_auth::RelayAuthLifecycle,
    adapter_routing::{valid, ScopeCache},
};
use crate::gateway::{
    parked_route_refusal::parked_profile_refusal,
    run_adapters_recovery::AdapterKey,
    session_authority::{AuthorityHost, SessionAuthority},
    session_contract::{AdmissionReceipt, AuthorityRefusal, SessionResult},
    session_envelope::NativeHost,
    session_ingress::NativeLane,
    session_ingress_live_turn::ConsumedInputs,
};
use crate::persistence::authority::admissions::AdmissionRepository;
use serde_json::Value;
use std::collections::VecDeque;

pub enum Ack {
    Accepted(AdmissionReceipt),
    Stopped,
    Parked,
    Refused,
}
struct Frame {
    request: String,
    event: Value,
}
pub struct AdmissionLane {
    key: AdapterKey,
    chat: String,
    pending: VecDeque<Frame>,
}
fn refused() -> AuthorityRefusal {
    AuthorityRefusal::new("permission_denied")
}
impl AdmissionLane {
    pub fn new(key: AdapterKey, chat: &str) -> SessionResult<Self> {
        if !valid(chat) {
            return Err(AuthorityRefusal::new("invalid_params"));
        }
        Ok(Self {
            key,
            chat: chat.into(),
            pending: VecDeque::new(),
        })
    }
    pub fn admit_relay_delivery(&mut self, request: &str, event: Value) -> SessionResult<()> {
        let source = &event["source"];
        if !valid(request)
            || source["platform"] != self.key.platform()
            || source["chat_id"] != self.chat.as_str()
            || source["profile"] != self.key.profile()
            || !source["user_id"].as_str().is_some_and(valid)
        {
            return Err(refused());
        }
        if self.pending.len() >= 512 {
            return Err(AuthorityRefusal::new("busy"));
        }
        self.pending.push_back(Frame {
            request: request.into(),
            event,
        });
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.pending.clear();
    }

    /// The host verifies the local principal against the normalized event at dispatch.
    /// No authority or role claims are imported from the relay.
    pub fn next<R: AdmissionRepository, H: AuthorityHost, N: NativeHost>(
        &mut self,
        state: &RelayAuthLifecycle,
        authority: &SessionAuthority<'_, R, H>,
        lane: &NativeLane<'_, R, N>,
        consumed: &mut ConsumedInputs,
        cache: &mut ScopeCache,
        authorize: impl FnOnce(&Value, &str, &str) -> SessionResult<()>,
    ) -> Option<(String, SessionResult<Ack>)> {
        let Frame { request, mut event } = self.pending.pop_front()?;
        let result = (|| {
            if *state != RelayAuthLifecycle::Ready {
                return Err(AuthorityRefusal::new("relay_unavailable"));
            }
            if lane.target.profile_id != self.key.profile() {
                return Err(refused());
            }
            for field in [
                "role_authorized",
                "delivered_via_upstream_relay",
                "allow_gateway_control",
                "_consumer_reply",
                "is_owner",
                "authorized",
                "is_admin",
                "_relay_arrival",
            ] {
                if let Some(map) = event.as_object_mut() {
                    map.remove(field);
                }
                if let Some(map) = event["source"].as_object_mut() {
                    map.remove(field);
                }
            }
            authorize(&event, &lane.actor.subject, &lane.target.session_id)?;
            authority.admit_native(lane, &event, &request, None)
        })();
        let ack = match result {
            Ok(receipt) => {
                cache.capture_scope(&self.key, &event["source"], false);
                Ok(Ack::Accepted(receipt))
            }
            Err(e) if e.reason == "stale_generation" && e.field.as_deref() == Some("route") => {
                consumed.remember_stopped(&event);
                Ok(Ack::Stopped)
            }
            Err(e) if e == parked_profile_refusal() || e.reason == "profile_parked" => {
                Ok(Ack::Parked)
            }
            Err(e)
                if matches!(
                    e.reason.as_str(),
                    "permission_denied"
                        | "invalid_params"
                        | "admission_conflict"
                        | "profile_mismatch"
                        | "not_found"
                ) =>
            {
                Ok(Ack::Refused)
            }
            Err(e) => Err(e),
        };
        Some((request, ack))
    }
}
