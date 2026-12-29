//! Recovery ownership around an explicitly supplied final send.
//! Only a small routing snapshot is durable. Never persist adapter secrets.
use crate::persistence::{
    authority::coordination::OwnerStamp, core::errors::PersistenceError,
    sqlite::gateway::_delivery_ledger::DeliveryObligationVerbs,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub struct FinalReply<'a> {
    pub session_key: &'a str,
    pub event: &'a Value,
    pub content: &'a str,
    pub adapter_profile: Option<&'a str>,
    pub routing_metadata: &'a Value,
    pub ephemeral: bool,
    pub private_check: Result<bool, ()>,
    pub command_prefix: &'a str,
}
pub fn reply_is_private(event: &Value, adapter_check: Result<bool, ()>) -> bool {
    event["_reply_private"]
        .as_bool()
        .unwrap_or_else(|| adapter_check.unwrap_or(true))
}
pub fn compute_obligation_id(session_key: &str, message_ref: &str, content: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{session_key}|{message_ref}|{content}"))
    )[..24]
        .to_owned()
}
pub struct DeliveryLedger<'a> {
    pub store: &'a DeliveryObligationVerbs,
    pub enabled: bool,
    pub owner: &'a OwnerStamp,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    None,
    OnReconnect,
    RedeliverOnLiveAdapter,
    ScheduleRetry,
}
pub struct SendOutcome {
    pub result: Value,
    pub obligation_id: Option<String>,
    pub wake: Wake,
    pub ledger_error: Option<PersistenceError>,
}
pub struct SendReceipt {
    pub result: Value,
    pub adapter_replaced: bool,
    /// True for a permanently unreachable chat, not a missing thread.
    pub dead_target: bool,
}
impl DeliveryLedger<'_> {
    pub fn record_final_obligation(
        &self,
        reply: &FinalReply<'_>,
    ) -> Result<Option<String>, PersistenceError> {
        let e = reply.event;
        let text = e["text"].as_str().unwrap_or_default().trim_start();
        let prefix = if reply.command_prefix.is_empty() {
            "!"
        } else {
            reply.command_prefix
        };
        if !self.enabled
            || reply.ephemeral
            || reply_is_private(e, reply.private_check)
            || text.starts_with('/')
            || text.starts_with(prefix)
        {
            return Ok(None);
        }
        let source = &e["source"];
        let field = |k: &str| source[k].as_str().filter(|s| !s.trim().is_empty());
        let (Some(platform), Some(chat)) = (field("platform"), field("chat_id")) else {
            return Err(PersistenceError::StoreUnavailable(
                "missing delivery destination".into(),
            ));
        };
        let reference = if e["ledger_message_id"].is_null() {
            &e["message_id"]
        } else {
            &e["ledger_message_id"]
        };
        let message = match reference {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let id = compute_obligation_id(reply.session_key, &message, reply.content);
        let mut snapshot = json!({});
        for k in ["scope_id", "user_id", "profile"] {
            if let Some(s) = reply.routing_metadata[k]
                .as_str()
                .filter(|s| !s.trim().is_empty())
            {
                snapshot[k] = json!(s)
            }
        }
        let metadata = snapshot
            .as_object()
            .filter(|m| !m.is_empty())
            .map(|_| snapshot.to_string());
        self.store.record_delivery_obligation(
            &id,
            reply.session_key,
            platform,
            chat,
            field("thread_id"),
            reply.content,
            reply.adapter_profile,
            self.owner,
            metadata.as_deref(),
        )?;
        self.store.mark_obligation_attempting(&id)?;
        Ok(Some(id))
    }
    pub fn finalize_final_obligation(
        &self,
        id: &str,
        receipt: &SendReceipt,
    ) -> Result<Wake, PersistenceError> {
        let result = &receipt.result;
        if result["success"] == true {
            self.store.mark_obligation_delivered(id)?;
            return Ok(Wake::None);
        }
        let error = result["error"].as_str().unwrap_or_default();
        if result["raw_response"]["permanent"] == true {
            self.store.mark_obligation_abandoned(id, error)?;
            return Ok(Wake::None);
        }
        self.store.mark_obligation_failed(id, error)?;
        Ok(match error.trim().to_ascii_lowercase().as_str() {
            "send_path_degraded" | "relay routing metadata unavailable"
                if receipt.adapter_replaced =>
            {
                Wake::RedeliverOnLiveAdapter
            }
            "send_path_degraded" | "relay routing metadata unavailable" => Wake::OnReconnect,
            _ if receipt.dead_target => Wake::None,
            _ => Wake::ScheduleRetry,
        })
    }
    /// The host consumes the wake hint. This layer never resends automatically.
    pub fn ledger_bracket(
        &self,
        reply: &FinalReply<'_>,
        send: impl FnOnce(Option<&str>, &Value) -> SendReceipt,
    ) -> SendOutcome {
        let (id, mut error) = match self.record_final_obligation(reply) {
            Ok(id) => (id, None),
            Err(e) => (None, Some(e)),
        };
        let receipt = send(id.as_deref(), reply.routing_metadata);
        let mut wake = Wake::None;
        if let Some(id) = &id {
            match self.finalize_final_obligation(id, &receipt) {
                Ok(hint) => wake = hint,
                Err(e) => error = Some(e),
            }
        }
        SendOutcome {
            result: receipt.result,
            obligation_id: id,
            wake,
            ledger_error: error,
        }
    }
    pub fn send_ledgered_final(
        &self,
        reply: &FinalReply<'_>,
        release_marker: impl FnOnce(),
        send: impl FnOnce(&str, &Value) -> SendReceipt,
    ) -> SendOutcome {
        self.ledger_bracket(reply, |id, metadata| {
            if id.is_some() {
                release_marker()
            }
            send(reply.content, metadata)
        })
    }
    pub fn ledger_attempted(
        &self,
        reply: &FinalReply<'_>,
        error: &str,
        dead_target: bool,
    ) -> SendOutcome {
        self.ledger_bracket(reply, |_, _| SendReceipt {
            result: json!({"success":false,"error":error}),
            adapter_replaced: false,
            dead_target,
        })
    }
}
