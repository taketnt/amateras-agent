//! Per-destination receipts. Never start a waiter or resend an ambiguous result.
use super::dm_delivery::{Destination, Sender};
use crate::gateway::{
    session_bot::{delivery_id, Actor},
    session_bot_cancel::{cancel, CancelAuthority},
    session_bot_mailbox::{BotResult, Mailbox},
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const FAN_OUT_WAIT_SECONDS: u64 = 32 * 60;
pub fn split_targets(target: &str, sender: &Sender<'_>) -> Vec<String> {
    let raw = target.trim().trim_start_matches('@');
    if raw.is_empty() {
        return vec![];
    }
    if !raw.contains(',') || sender.resolve_local_name(raw).is_some() {
        return vec![raw.to_owned()];
    }
    let mut seen = BTreeSet::new();
    raw.split(',')
        .map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
        .filter(|s| seen.insert(super::dm_chain::recipient_key(s, sender)))
        .map(str::to_owned)
        .collect()
}
pub fn fan_out(acks: Vec<Value>) -> Value {
    let sent = acks.iter().any(|a| {
        a["error"].is_null() || matches!(a["status"].as_str(), Some("ambiguous" | "pending"))
    });
    json!({"status":if sent{"queued"}else{"failed"},"fan_out":acks,
        "detail":if sent{"Do not resend to a teammate whose entry has no error."}else{"No successful acknowledgements."}})
}
pub fn outcome(output: &str, returncode: i32, stdout: &str, stderr: &str) -> Value {
    let text = stdout.trim();
    if output == "json" || returncode != 0 {
        if let Some(Value::Object(mut fields)) = text
            .lines()
            .last()
            .and_then(|line| serde_json::from_str(line).ok())
        {
            fields.remove("delivery_id");
            let failed = fields
                .get("error")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            fields
                .entry("status")
                .or_insert(json!(if failed { "failed" } else { "settled" }));
            return Value::Object(fields);
        }
    }
    if returncode == 0 {
        return json!({"status":"settled","reply":if text.is_empty(){"(empty reply)"}else{text}});
    }
    let said = super::failure_reasons::turn_failure_text(stdout, stderr);
    if said.to_lowercase().contains("do not resend") {
        return json!({"status":"pending","detail":said});
    }
    json!({"status":"failed","error":if said.is_empty(){format!("delivery runner exited {returncode}")}else{said}})
}
pub fn cancel_own_delivery<A: CancelAuthority>(
    sender: &Sender<'_>,
    target: &str,
    id: &str,
    store: &Mailbox<'_>,
    host: &mut A,
    actor: &Actor<'_>,
    now: f64,
) -> BotResult<Value> {
    delivery_id(id)?;
    let Destination::Local(profile) = sender.resolve(target)? else {
        return Err("not_local");
    };
    if profile != actor.profile {
        return Err("profile_mismatch");
    }
    let author = format!("bot:{}", sender.me);
    let r = store.read_receipt(id)?.ok_or("not_found")?.value;
    if r["principal_id"] != actor.subject
        || r["author"]["id"] != author.as_str()
        || !actor.submit
        || actor.subject.is_empty()
        || store.home() != host.profile_home()
    {
        return Err("permission_denied");
    }
    if matches!(
        r["status"].as_str(),
        Some("settled" | "failed" | "cancelled" | "ambiguous")
    ) {
        return Ok(
            json!({"delivery_id":id,"status":r["status"],"detail":"Delivery already finished or uncertain. No cancellation issued."}),
        );
    }
    let answer = cancel(
        store,
        host,
        actor,
        &json!({"id":id,"profile":profile,"author_id":author}),
        now,
    )?;
    let status = match answer["status"].as_str() {
        Some("cancelled") => "cancelled",
        Some("stopping") => "stopping",
        _ => answer["receipt_status"].as_str().unwrap_or("terminal"),
    };
    Ok(
        json!({"delivery_id":id,"status":status,"detail":match status{"cancelled"=>"Withdrawn before execution.","stopping"=>"Stop requested for the active turn.",_=>"Delivery already finished."}}),
    )
}

crate::native::patterns::compiled!(HEX_ID_PATTERN, r#"\A(?:[0-9a-f]{32,64})\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        output => "text",
    }
    Record {
        admission_id,
    }
    Result {
        status,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        receipt_status,
        status,
    }
    Parsed {
        error,
    }
}

crate::native::inputs::required! {
    Entry {
        command,
        delivery_id,
        dm_file,
        label,
    }
    Record {
        status,
    }
    Started {
        detail,
        error,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ack {
        delivery_id,
        error,
    }
    Started {
        error,
        process_id,
        reply_delivery,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_outcome remove ["outcome"] => null,
    }
}

crate::native::inputs::checks! {
    Record {
        has_admission_id ["admission_id"] truthy,
    }
    Started {
        has_error ["error"] truthy,
        reply_delivery_is_poll ["reply_delivery"] eq => "poll",
    }
}
