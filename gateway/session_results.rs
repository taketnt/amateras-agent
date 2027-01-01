//! Result capture and fenced admission settlement. Redaction is supplied by the host.
use crate::{
    persistence::{authority::admissions::*, core::errors::AuthorityRefusal},
    session_rules::results::compact_result,
};
use serde_json::{json, Value};

pub fn record_unexecuted_failure(
    capture: &mut Object,
    reply: &str,
    error: Option<&str>,
    reason: Option<&str>,
) {
    if capture.contains_key("result") {
        return;
    }
    let message = error
        .filter(|s| !s.is_empty())
        .or_else(|| (!reply.is_empty()).then_some(reply))
        .unwrap_or("The admitted turn failed.");
    let mut result =
        json!({"final_response":"","messages":[],"failed":true,"completed":false,"error":message});
    if let Some(r) = reason.filter(|r| !r.is_empty()) {
        result["failure_reason"] = json!(r);
    }
    capture.insert("result".into(), result);
}
pub fn record_terminal_failure(capture: &mut Object, result: Value) {
    capture.insert("terminal_result".into(), result);
}
fn inline_media(s: &str) -> bool {
    let Some((mime, data)) = s
        .strip_prefix("data:")
        .and_then(|v| v.split_once(";base64,"))
    else {
        return false;
    };
    mime.split_once('/').is_some_and(|(a, b)| {
        [a, b].iter().all(|v| {
            !v.is_empty()
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
        })
    }) && data
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || b"+/=".contains(&b))
}
fn redact(v: &mut Value, filter: &impl Fn(&str) -> String) {
    match v {
        Value::String(s) if !inline_media(s) => *s = filter(s),
        Value::Array(a) => a.iter_mut().for_each(|v| redact(v, filter)),
        Value::Object(m) => m.values_mut().for_each(|v| redact(v, filter)),
        _ => (),
    }
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}
pub fn prepare_result(
    row: &AdmissionRecord,
    response: &str,
    mut outcome: Settlement,
    result: Option<Value>,
    filter: &impl Fn(&str) -> String,
) -> ResultRow<(Settlement, Object)> {
    let mut full = result
        .unwrap_or_else(|| json!({"result":{"final_response":response,"messages":[]},"usage":{}}));
    let value = full
        .get_mut("result")
        .filter(|v| v.is_object())
        .ok_or_else(|| AuthorityRefusal::new("invalid_params"))?;
    if truth(&value["interrupted"]) {
        outcome = Settlement::Interrupted;
    } else if truth(&value["failed"]) || truth(&value["error"]) {
        outcome = Settlement::Failed;
    }
    match &outcome {
        Settlement::Failed => {
            value["failed"] = json!(true);
            value["completed"] = json!(false);
        }
        Settlement::Interrupted => {
            value["interrupted"] = json!(true);
            value["completed"] = json!(false);
        }
        Settlement::Completed if value["silenced"] == true => {
            value["final_response"] = json!("");
            value["pre_transform_response"] = Value::Null;
        }
        _ => (),
    }
    let mut compact = compact_result(&full, row.payload.get("text").unwrap_or(&Value::Null));
    redact(&mut compact, filter);
    Ok((
        outcome,
        compact
            .as_object()
            .cloned()
            .ok_or_else(|| AuthorityRefusal::new("invalid_params"))?,
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn finish_result(
    store: &impl AdmissionRepository,
    epoch: i64,
    row: &AdmissionRecord,
    response: &str,
    outcome: Settlement,
    result: Option<Value>,
    filter: &impl Fn(&str) -> String,
    transfers: Option<SteerTransfers>,
    boundary: Option<TurnBoundary>,
) -> ResultRow<(AdmissionRecord, String)> {
    let generation = row
        .generation
        .ok_or_else(|| AuthorityRefusal::new("invalid_params"))?;
    if let Some(saved) = store.settled_result(&row.admission_id, Some(epoch), Some(generation))? {
        if let Some(result) = saved.result {
            let answer = result
                .get("result")
                .and_then(|v| v["final_response"].as_str())
                .unwrap_or_default();
            return Ok((saved.record, answer.into()));
        }
    }
    let (outcome, result) = prepare_result(row, response, outcome, result, filter)?;
    let silenced = result.get("result").is_some_and(|v| v["silenced"] == true);
    let record = store.settle(
        epoch,
        &row.admission_id,
        generation,
        Settle {
            outcome,
            result: Some(result),
            transfers,
            boundary,
        },
    )?;
    Ok((
        record,
        if silenced {
            String::new()
        } else {
            response.into()
        },
    ))
}
pub fn admission_result(store: &impl AdmissionRepository, id: &str) -> ResultRow<Option<Object>> {
    Ok(store
        .settled_result(id, None, None)?
        .and_then(|saved| saved.result))
}

crate::native::patterns::compiled!(
    INLINE_MEDIA_PATTERN,
    r#"\A(?:data:[\w.+-]+/[\w.+-]+;base64,[A-Za-z0-9+/=\s]*)\z"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        transcript_mark,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        error,
        failed,
        interrupted,
        silenced,
    }
}

crate::native::inputs::required! {
    Captured {
        result,
    }
    Result {
        result,
    }
    Row {
        admission_id,
        generation,
        payload,
        target_session_id,
    }
    Stored {
        result,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Captured {
        result ["result"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Value {
        failed_or_error ["failed", "error"],
    }
}

crate::native::inputs::assign! {
    Captured {
        set_result ["result"],
        set_terminal_result ["terminal_result"],
    }
    Value {
        set_completed ["completed"] => false,
    }
}

crate::native::inputs::checks! {
    Value {
        has_error ["error"] truthy,
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
        silenced_is_true ["silenced"] eq => true,
    }
}

pub fn captured_resolution(
    row: &AdmissionRecord,
    capture: Value,
    filter: &impl Fn(&str) -> String,
) -> ResultRow<crate::persistence::authority::admissions::CapturedResult> {
    use crate::persistence::authority::admissions::{CapturedOutcome, CapturedResult};
    let (outcome, result) = prepare_result(row, "", Settlement::Completed, Some(capture), filter)?;
    let outcome = match outcome {
        Settlement::Completed => CapturedOutcome::Completed,
        Settlement::Interrupted => CapturedOutcome::Interrupted,
        Settlement::Failed | Settlement::Rejected => CapturedOutcome::Failed,
    };
    Ok(CapturedResult { outcome, result })
}

/// Prefer committed data to a snapshot of the result shown during a
/// storage failure. Neither the capture envelope nor its private keys leave.
pub fn attach_result(
    receipt: &mut Value,
    saved: Option<Value>,
    shown: Option<Value>,
) -> ResultRow<()> {
    if receipt["status"] != "terminal" {
        return Ok(());
    }
    let Some(full) = saved.or(shown) else {
        return Ok(());
    };
    let bad = || AuthorityRefusal::new("storage_unavailable");
    let result = full.get("result").ok_or_else(bad)?;
    let usage = match full.get("usage") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        _ => return Err(bad().into()),
    };
    receipt["result"] = result.clone();
    receipt["usage"] = usage;
    Ok(())
}

/// Visibility of a completion frame on the owner's event stream. Match
/// both fences before allowing a live snapshot to affect the stored view.
pub struct ReceiptPublication {
    pub epoch: i64,
    pub generation: i64,
    /// None while the completion is being published.
    pub shown: Option<Settlement>,
}
impl ReceiptPublication {
    pub fn project(&self, receipt: &mut Value) -> bool {
        if self.epoch < 1
            || self.generation < 1
            || receipt["authority_epoch"] != self.epoch
            || receipt["execution_generation"] != self.generation
            || receipt["status"] == "queued"
        {
            return false;
        }
        match &self.shown {
            None => {
                receipt["status"] = json!("started");
                receipt["outcome"] = Value::Null;
                if let Some(obj) = receipt.as_object_mut() {
                    for field in ["steer_evidence", "result", "usage"] {
                        obj.remove(field);
                    }
                }
                false
            }
            Some(outcome) => {
                if receipt["status"] != "terminal" {
                    receipt["status"] = json!("terminal");
                    receipt["outcome"] = json!(match outcome {
                        Settlement::Completed => "completed",
                        Settlement::Interrupted => "interrupted",
                        Settlement::Failed => "failed",
                        Settlement::Rejected => "rejected",
                    });
                }
                true
            }
        }
    }
}
