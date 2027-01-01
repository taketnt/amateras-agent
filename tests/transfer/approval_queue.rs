use super::fixture::*;
pub use amateras_agent::{
    approval::{
        gate::{Settlement, TextReply},
        notify_lease::{NotifyLease, Registry},
    },
    gateway::{
        approval_actor::{Actor, Authority, Scope as ChatScope},
        session_pending_controls::GatewayRequest,
        slash_access::ChatKind,
    },
};
pub use std::sync::{mpsc::Receiver, Arc};
pub fn sender(room: &str, user: &str) -> Actor {
    ChatScope::new("slack", "space", room, ChatKind::Group)
        .unwrap()
        .sender(user)
        .unwrap()
}
pub fn owner() -> Actor {
    sender("room", "sender")
}
pub fn request<'a>(
    route: &'a str,
    data: &'a Value,
    lease: Option<&'a NotifyLease>,
) -> GatewayRequest<'a> {
    GatewayRequest {
        route,
        data,
        timeout: Some(10.0),
        authority: Authority::requester_only(&owner()),
        lease,
    }
}
pub fn open(p: &mut PendingControls, route: &str, data: Value) -> Receiver<Settlement> {
    p.register_gateway(request(route, &data, None), 10., Value::clone)
        .unwrap()
}
pub fn data(id: &str) -> Value {
    json!({"request_id":id,"command":"run","description":"review"})
}
pub fn expected_answer(choice: Choice) -> Settlement {
    Settlement::Answer {
        choice,
        include: None,
        reason: None,
    }
}
pub fn reply_text(ids: &[String], choice: Choice) -> TextReply<'_> {
    TextReply {
        ids,
        choice,
        admitted: true,
        include: None,
        reason: None,
    }
}
pub fn submit(p: &mut PendingControls, params: Value, now: f64) -> ControlResult {
    p.respond(&actor(), "approval", &params, now, |_, _, _, _, _| {
        panic!("local request forwarded")
    })
}
pub fn replay(p: &mut PendingControls, now: f64) -> Value {
    p.replay_approvals(&actor(), &json!({"session_id":"s"}), false, now, |_| false)
        .unwrap()["approvals"]
        .clone()
}
