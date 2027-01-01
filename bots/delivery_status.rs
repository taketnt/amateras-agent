//! Sender-filtered view over the gateway's revision-fenced receipts.
use crate::gateway::session_bot_mailbox::{BotResult, Mailbox};
use serde_json::{json, Value};
pub const FAILED_VISIBLE_SECONDS: f64 = 86400.0;
pub const PREVIEW_CHARS: usize = 140;
pub fn delivery_state(
    receipt: &str,
    admission: Option<&str>,
    waiting: Option<&str>,
) -> Option<&'static str> {
    match receipt {
        "failed" | "cancelled" | "ambiguous" => Some("failed"),
        "queued" | "claimed" | "canonical" => Some(match admission {
            Some("unknown") => "failed",
            Some("started") if waiting.is_some_and(|v| !v.is_empty()) => "waiting_on_you",
            Some("started") => "working",
            Some("queued") => "queued",
            Some("terminal") => "claimed",
            _ if receipt == "claimed" => "claimed",
            _ => "queued",
        }),
        _ => None,
    }
}
pub fn preview(message: &str) -> String {
    let s = message
        .split_once("): ")
        .filter(|(h, _)| h.starts_with("Message from "))
        .map_or(message, |(_, body)| body);
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() > PREVIEW_CHARS {
        clean.chars().take(PREVIEW_CHARS - 1).chain(['…']).collect()
    } else {
        clean
    }
}
/// Mailboxes must be scoped to the authenticated sender's roster.
pub fn list_sender_deliveries(
    sender: &str,
    profiles: &[(&str, &Mailbox<'_>)],
    now: f64,
    mut live: impl FnMut(&str, &str) -> BotResult<(Option<String>, Option<String>)>,
) -> BotResult<Vec<Value>> {
    if sender.is_empty() || !now.is_finite() {
        return Err("invalid_params");
    }
    let author = format!("bot:{sender}");
    let mut rows = Vec::new();
    for &(name, store) in profiles {
        if name == sender {
            continue;
        }
        for receipt in store.scan_receipts()?.0 {
            let r = receipt.value;
            if r["author"]["id"] != author.as_str() {
                continue;
            }
            let status = r["status"].as_str().unwrap_or("");
            let Some(initial) = delivery_state(status, None, None) else {
                continue;
            };
            let (admission, waiting) = if initial == "failed" {
                if now - receipt.updated > FAILED_VISIBLE_SECONDS {
                    continue;
                }
                (None, None)
            } else {
                let id = r["retry_admission_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| r["admission_id"].as_str())
                    .unwrap_or("");
                if id.is_empty() {
                    (None, None)
                } else {
                    live(name, id)?
                }
            };
            let Some(state) = delivery_state(status, admission.as_deref(), waiting.as_deref())
            else {
                continue;
            };
            let handle = if name == "default" && !profiles.iter().any(|(n, _)| *n == "amateras") {
                "amateras"
            } else {
                name
            };
            let mut row = json!({"delivery_id":r["delivery_id"],"target":name,"target_handle":handle,"state":state,"since":receipt.updated,"preview":preview(r["message"].as_str().unwrap_or(""))});
            if state == "waiting_on_you" {
                row["waiting_on"] = json!(waiting);
            }
            if state == "failed" {
                row["reason"] = json!(if status == "ambiguous"
                    || admission.as_deref() == Some("unknown")
                {
                    "unknown_outcome"
                } else {
                    r["reason"].as_str().filter(|s| !s.is_empty()).unwrap_or(
                        if status == "cancelled" {
                            "cancelled"
                        } else {
                            "unknown"
                        },
                    )
                });
                if let Some(e) = r["error"].as_str().filter(|s| !s.is_empty()) {
                    row["error"] = json!(e.chars().take(500).collect::<String>());
                }
            }
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| {
        b["since"]
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&a["since"].as_f64().unwrap_or_default())
    });
    Ok(rows)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        admission_id || "",
        error,
        message,
        retry_admission_id,
    }
}

crate::native::inputs::required! {
    Record {
        error,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Record {
        retry_admission_id_or_admission_id ["retry_admission_id", "admission_id"],
    }
}

crate::native::inputs::assign! {
    Row {
        set_error ["error"],
        set_reason ["reason"],
        set_waiting_on ["waiting_on"],
    }
}

crate::native::inputs::checks! {
    Record {
        has_error ["error"] truthy,
        status_is_ambiguous ["status"] eq => "ambiguous",
        status_is_cancelled ["status"] eq => "cancelled",
    }
}
