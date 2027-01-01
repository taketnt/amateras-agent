//! Resolve a sender-scoped destination before accepting any message.
use super::{
    live_delivery,
    relay::{delivery_turn_author, resolve_remote_target},
    roster_probe::{valid_name, Roster},
};
use crate::gateway::{
    session_bot::{Actor, DeliveryAuthority},
    session_bot_mailbox::{BotResult, Mailbox},
};
use serde_json::{json, Value};

pub const MESSAGE_MAX_CHARS: usize = 100_000;
pub const REPLY_COMPLETION_CHARS: usize = MESSAGE_MAX_CHARS + 2000;
pub const LIVE_WAIT_SECONDS: u64 = 300;
pub const LIVE_WAIT_MAX_SECONDS: u64 = 1800;

pub struct Sender<'a> {
    pub me: &'a str,
    pub roster: &'a Roster,
    pub turn_author: Option<&'a str>,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Destination {
    Local(String),
    Peer { peer: String, profile: String },
    Relay { connection: String, profile: String },
}
impl Destination {
    pub fn key(&self) -> String {
        match self {
            Self::Local(name) => format!("bot:{name}"),
            Self::Peer { peer, profile } => format!("peer:{peer}/{profile}").to_ascii_lowercase(),
            Self::Relay {
                connection,
                profile,
            } => format!("bot:{connection}/{profile}"),
        }
    }
}
impl Sender<'_> {
    pub fn resolve_local_name(&self, target: &str) -> Option<String> {
        let claims = self.roster.local_claims(target);
        if claims.len() == 1 {
            claims.into_iter().next()
        } else {
            None
        }
    }
    pub fn resolve(&self, target: &str) -> BotResult<Destination> {
        if !valid_name(self.me) || !self.roster.profiles.contains_key(self.me) {
            return Err("permission_denied");
        }
        let name = target.trim().trim_start_matches('@');
        if name.is_empty() {
            return Err("invalid_target");
        }
        let claims = self.roster.local_claims(name);
        let (peer, profile) = name.split_once('/').unwrap_or((name, "default"));
        let peer = peer.to_ascii_lowercase();
        let dest = if name.contains('/') || self.roster.peers.contains(&peer) {
            if !valid_name(&peer) || !valid_name(profile) || !self.roster.peers.contains(&peer) {
                return Err("unknown_peer");
            }
            if !name.contains('/') && claims.iter().any(|n| n != self.me) {
                return Err("ambiguous_target");
            }
            Destination::Peer {
                peer,
                profile: profile.into(),
            }
        } else if !name.contains('@') && claims.len() > 1 {
            return Err("ambiguous_target");
        } else if !name.contains('@') && claims.len() == 1 && !claims.contains(self.me) {
            Destination::Local(claims.into_iter().next().ok_or("not_found")?)
        } else if let Some(r) = resolve_remote_target(name, &self.roster.remote)? {
            let connection = r["connection_id"]
                .as_str()
                .filter(|s| valid_name(s))
                .ok_or("invalid_target")?;
            let profile = r["profile"]
                .as_str()
                .filter(|s| valid_name(s))
                .ok_or("invalid_target")?;
            if r["online"] == false {
                return Err("runtime_offline");
            }
            Destination::Relay {
                connection: connection.into(),
                profile: profile.into(),
            }
        } else if claims.contains(self.me) {
            return Err("self_delivery");
        } else {
            return Err("not_found");
        };
        if self.turn_author == Some(dest.key().as_str()) {
            return Err("reply_in_current_turn");
        }
        Ok(dest)
    }
}
pub struct Dispatch {
    pub destination: Destination,
    pub author: Value,
    pub message: String,
    pub expects_reply: bool,
}
pub fn dispatch(
    sender: &Sender<'_>,
    target: &str,
    message: &str,
    expects_reply: bool,
) -> BotResult<Dispatch> {
    if message.trim().is_empty() || message.chars().count() > MESSAGE_MAX_CHARS {
        return Err("invalid_message");
    }
    let destination = sender.resolve(target)?;
    let author = delivery_turn_author(sender.me, sender.roster.handle(sender.me), None)
        .ok_or("invalid_author")?;
    Ok(Dispatch {
        destination,
        author,
        message: message.into(),
        expects_reply,
    })
}
/// Execute a previously authorized local send against a pinned active session.
pub fn deliver_local(
    plan: &Dispatch,
    id: &str,
    store: &Mailbox<'_>,
    host: &mut dyn DeliveryAuthority,
    actor: &Actor<'_>,
    now: f64,
) -> BotResult<Value> {
    let Destination::Local(profile) = &plan.destination else {
        return Err("not_local");
    };
    if profile != actor.profile {
        return Err("profile_mismatch");
    }
    let pin = live_delivery::find_canonical_live_owner(store, host, actor)?;
    let params = json!({"id":id,"profile":profile,"session_id":pin["session_id"],"message":plan.message,"author":plan.author});
    live_delivery::deliver_to_live_owner(store, host, actor, &params, now)
}

pub fn lookup_blocked_detail(key: &str) -> Option<&'static str> {
    match key {
        "waiting_approval" => {
            Some("is waiting for its user to approve a command in its own Bot Chat")
        }
        "waiting_clarify" => {
            Some("is waiting for its user to answer a question in its own Bot Chat")
        }
        "paused" => {
            Some("is not starting new turns right now (its gateway is restarting or updating)")
        }
        _ => None,
    }
}

crate::native::patterns::compiled!(
    PEER_TARGET_PATTERN,
    r#"^([a-z0-9][a-z0-9_-]{0,63})/([a-zA-Z0-9][a-zA-Z0-9_-]{0,63})$"#
);

crate::native::patterns::compiled!(LOCAL_TARGET_PATTERN, r#"^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        reason,
        refused,
        target_state,
    }
}

pub const DM_STALE_SECONDS: usize = 24 * 60 * 60;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        error,
        notify_on_complete,
        status,
    }
}

crate::native::inputs::required! {
    Envelope {
        id,
    }
    Intent {
        delivery_id,
        message,
        owner,
    }
    Match {
        connection_id,
        connection_label,
        handle,
    }
    Notification {
        detail,
        error,
        process_id,
    }
    Parsed {
        error,
    }
    Record {
        delivery_id,
        profile_home,
        status,
    }
    Result {
        reply_delivery,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Notification {
        error,
        process_id,
        reply_delivery => "notification",
    }
    Parsed {
        session_id || "",
    }
    Refusal {
        holder_age_minutes,
        holder_pid,
        holder_surface,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_detail ["detail"],
        set_peers ["peers"],
        set_target_state ["target_state"],
        set_teammates ["teammates"],
    }
    Result {
        set_detail ["detail"],
        set_notification_error ["notification_error"],
        set_process_id ["process_id"],
        set_reply_delivery ["reply_delivery"],
        set_target_state ["target_state"],
    }
}

crate::native::inputs::checks! {
    Notification {
        has_error ["error"] truthy,
        has_process_id ["process_id"] truthy,
    }
    Parsed {
        has_error ["error"] truthy,
        notify_on_complete_is_false ["notify_on_complete"] eq => false,
        status_is_pending_approval ["status"] eq => "pending_approval",
    }
    Record {
        refused_is_true ["refused"] eq => true,
    }
}
