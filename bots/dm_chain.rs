//! A send is reserved before dispatch. Only a proven non-send releases its hop.
use super::{
    dm_coordination::{fan_out, split_targets},
    dm_delivery::{dispatch, Dispatch, Sender},
};
use crate::gateway::session_bot_mailbox::BotResult;
use serde_json::{json, Value};
pub fn recipient_key(raw: &str, sender: &Sender<'_>) -> String {
    sender.resolve(raw).map(|d| d.key()).unwrap_or_else(|_| {
        format!(
            "unresolved:{}",
            raw.trim().trim_start_matches('@').to_ascii_lowercase()
        )
    })
}
pub enum Permit {
    NotifyOnly,
    Reply,
}
pub enum Ack {
    Accepted(Value),
    NotSent(&'static str),
    Ambiguous,
}
pub trait SendGate {
    /// Check sender, channel policy, duplicate ask, chain budget and explicit permission atomically.
    fn reserve(&mut self, key: &str, plan: &Dispatch) -> BotResult<Permit>;
    fn release(&mut self, key: &str);
    /// Submit once under the reserved identity. An uncertain outcome must be Ambiguous.
    fn submit(&mut self, key: &str, plan: &Dispatch) -> Ack;
}
pub fn send_gated(
    raw: &str,
    reply: bool,
    body: &str,
    sender: &Sender<'_>,
    gate: &mut impl SendGate,
) -> Value {
    let targets = split_targets(raw, sender);
    if targets.is_empty() {
        return json!({"error":"invalid_target"});
    }
    let mut acks = Vec::new();
    for t in &targets {
        let result = (|| -> BotResult<Value> {
            let mut plan = dispatch(sender, t, body, reply)?;
            let key = plan.destination.key();
            if matches!(gate.reserve(&key, &plan)?, Permit::NotifyOnly) {
                plan.expects_reply = false;
            }
            match gate.submit(&key, &plan) {
                Ack::Accepted(v) if v.is_object() => Ok(v),
                Ack::NotSent(reason) => {
                    gate.release(&key);
                    Err(reason)
                }
                _ => Ok(
                    json!({"status":"ambiguous","detail":"Delivery outcome unknown. Do not resend."}),
                ),
            }
        })();
        let mut ack = result.unwrap_or_else(|e| json!({"status":"failed","error":e}));
        if targets.len() == 1 {
            return ack;
        }
        ack["to"] = json!(format!("@{t}"));
        acks.push(ack);
    }
    fan_out(acks)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        url || "",
    }
}

crate::native::inputs::required! {
    Row {
        connection_id,
        profile,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ack {
        error,
        status,
    }
    Combined {
        fan_out => [],
    }
    Doc {
        bot_peers,
    }
}

crate::native::inputs::assign! {
    Combined {
        set_fan_out ["fan_out"],
    }
}
