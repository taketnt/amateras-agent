use serde_json::{json, Value};

pub fn parked_outcome<'a>(
    records: impl IntoIterator<Item = &'a Value>,
    execution_id: &str,
) -> Option<super::delivery_outcome::Outcome> {
    let mut failure = None;
    for record in records {
        if record["job"]["execution_id"] != execution_id {
            continue;
        }
        match record["status"].as_str() {
            Some("queued") => {
                return Some(super::delivery_outcome::Outcome {
                    status: "queued".into(),
                    error: None,
                })
            }
            Some("failed" | "ambiguous" | "claimed") => {
                let error = record["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Bot Chat delivery failed");
                failure = Some(super::delivery_outcome::Outcome {
                    status: "failed".into(),
                    error: Some(error.into()),
                });
            }
            _ => {}
        }
    }
    failure
}

pub fn retry(record: &mut Value, now: f64, rejection: Option<(&str, &Value)>) {
    if let Some((reason, data)) = rejection.filter(|(_, data)| data["admitted"] != true) {
        let reason = if matches!(reason, "admission_conflict" | "not_found")
            && data["field"] == "session_id"
        {
            data["detail"].as_str().unwrap_or_default()
        } else {
            reason
        };
        if matches!(
            reason,
            "permission_denied"
                | "invalid_params"
                | "profile_mismatch"
                | "session_missing"
                | "session_reset"
                | "session_ended"
        ) {
            let count = record["refusals"].as_u64().unwrap_or(0).saturating_add(1);
            record["refusals"] = count.into();
            if count >= 3 {
                record["status"] = "failed".into();
                record["error"] = format!("Bot Chat delivery refused: {reason}").into();
                return;
            }
        }
    }
    let delay = record["delay"]
        .as_u64()
        .unwrap_or(0)
        .saturating_mul(2)
        .clamp(30, 900);
    record["delay"] = delay.into();
    if delay > 30 {
        record["retry_at"] = (now + delay as f64).into();
    }
}

/// Only queued records can be forwarded. A claimed record has uncertain effects.
pub fn dispose(
    record: &mut Value,
    now: f64,
    warnings_enabled: bool,
    deliver: impl FnOnce(&Value) -> Option<Result<Value, (String, Value)>>,
) -> bool {
    if record["status"] != "queued" || record["retry_at"].as_f64().is_some_and(|t| t > now) {
        return false;
    }
    let tracked = record["job"]["execution_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty());
    let missing: Vec<_> = ["id", "home", "content"]
        .into_iter()
        .filter(|k| record[*k].as_str().is_none_or(str::is_empty))
        .collect();
    if !missing.is_empty() || (!record["job"].is_null() && !record["job"].is_object()) {
        let problem = if missing.is_empty() {
            "job is not an object".into()
        } else {
            format!("missing {}", missing.join(", "))
        };
        record["status"] = json!(if tracked { "failed" } else { "ambiguous" });
        record["error"] =
            format!("malformed legacy bot-chat record ({problem}); not delivered").into();
        return true;
    }
    if record["for_failure"] == true && !warnings_enabled {
        record["status"] = "suppressed".into();
        record["error"] = Value::Null;
        return true;
    }
    let Some(result) = deliver(record) else {
        return false;
    };
    match result {
        Err((reason, data)) => retry(record, now, Some((&reason, &data))),
        Ok(receipt) => {
            record["receipt_status"] = receipt["status"].clone();
            if receipt["admission_id"]
                .as_str()
                .is_some_and(|v| !v.is_empty())
                || (!tracked && receipt["status"] == "queued")
            {
                record["status"] = "transferred".into();
                record["admission_id"] = receipt["admission_id"].clone();
                record["error"] = Value::Null;
            } else {
                let reason = receipt["reason"]
                    .as_str()
                    .or_else(|| receipt["error"].as_str())
                    .unwrap_or("no admission");
                record["status"] = "failed".into();
                record["error"] = format!("Bot Chat delivery refused: {reason}").into();
            }
        }
    }
    true
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        execution_id,
        id,
    }
    Record {
        delay => 0,
        for_failure,
        refusals => 0,
        retry_at => 0,
        status,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        admission_id,
        error || "no admission",
        reason,
        status,
    }
}

crate::native::inputs::required! {
    Job {
        execution_id,
        id,
    }
    Record {
        content,
        delay,
        home,
        refusals,
        status,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Receipt {
        reason_or_error ["reason", "error"],
    }
}

crate::native::inputs::edits! {
    Job {
        setdefault_bot_chat_delivery_receipts insert ["_bot_chat_delivery_receipts"] => {},
    }
}

crate::native::inputs::assign! {
    Record {
        set_delay ["delay"],
        set_receipt_status ["receipt_status"],
        set_refusals ["refusals"],
        set_retry_at ["retry_at"],
    }
}

crate::native::inputs::checks! {
    Job {
        has_id ["id"] truthy,
    }
    Receipt {
        has_admission_id ["admission_id"] truthy,
        status_is_queued ["status"] eq => "queued",
    }
    Record {
        has_for_failure ["for_failure"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uncertain_sends_are_not_repeated() {
        let mut r = json!({"status":"claimed","job":{"execution_id":"e"}});
        assert!(!dispose(&mut r, 1., true, |_| panic!()));
        let queued = json!({"status":"queued","job":{"execution_id":"e"}});
        assert_eq!(parked_outcome([&r, &queued], "e").unwrap().status, "queued");
    }
    #[test]
    fn third_refusal_stops_retries() {
        let mut r = json!({"status":"queued"});
        for _ in 0..3 {
            retry(&mut r, 10., Some(("permission_denied", &Value::Null)));
        }
        assert_eq!(r["status"], "failed");
        assert_eq!(r["retry_at"], 70.0);
    }
}
