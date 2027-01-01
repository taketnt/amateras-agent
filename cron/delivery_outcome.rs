//! Reconcile durable queue dispositions with execution and job history.
use super::{
    delivery_queue::{DeliveryEvent, DeliveryQueue},
    executions::{Execution, Ledger},
    jobs_error_text::sanitize_persisted_error,
    jobs_normalize::truthy,
};
use rusqlite::Result;
use serde_json::{json, Value};
use std::collections::HashMap;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub status: String,
    pub error: Option<String>,
}
pub fn settled_outcome(
    queue: &DeliveryQueue,
    id: &str,
    parked: Option<Outcome>,
) -> Result<Option<Outcome>> {
    let Some(row) = queue.get_status(id)? else {
        return Ok(None);
    };
    if !row.terminal() {
        return Ok(None);
    }
    if row.status == "delivered" && parked.is_some() {
        return Ok(parked.filter(|v| v.status != "queued"));
    }
    let error = row.delivery_error();
    let status = if error.is_some() {
        "failed".into()
    } else {
        row.status
    };
    Ok(Some(Outcome { status, error }))
}
/// Call with the current job inside its write lock. A late result must
/// never overwrite the status of a newer canonical completion.
pub fn settle_job_record(
    job: &mut Value,
    execution_id: &str,
    delivery_error: Option<&str>,
) -> bool {
    if job["canonical_completions"]
        .as_array()
        .and_then(|a| a.last())
        .and_then(Value::as_str)
        != Some(execution_id)
    {
        return false;
    }
    let error = delivery_error
        .filter(|s| !s.is_empty())
        .map(sanitize_persisted_error);
    if job["last_status"] == "delivery_queued" {
        job["last_status"] = json!(if error.is_some() {
            "delivery_failed"
        } else {
            "ok"
        })
    }
    job["last_delivery_error"] = json!(error);
    true
}
pub fn settle_queued_delivery(
    queue: &DeliveryQueue,
    ledger: &Ledger,
    job: &mut Value,
    id: &str,
    parked: Option<Outcome>,
) -> Result<bool> {
    let Some(job_id) = job["id"].as_str().filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    if id.is_empty() {
        return Ok(false);
    }
    let Some(outcome) = settled_outcome(queue, id, parked)? else {
        return Ok(false);
    };
    let Some(execution) = ledger.get_execution(id)? else {
        return Ok(false);
    };
    if execution.job_id != job_id {
        return Ok(false);
    }
    ledger.settle_delivery_outcome(id, &outcome.status)?;
    if ledger
        .latest_execution(job_id)?
        .is_some_and(|row| row.id == id)
    {
        settle_job_record(job, id, outcome.error.as_deref());
    }
    Ok(true)
}
pub fn settle_quietly(
    queue: &DeliveryQueue,
    ledger: &Ledger,
    job: &mut Value,
    id: &str,
    parked: Option<Outcome>,
) {
    let _ = settle_queued_delivery(queue, ledger, job, id, parked);
}
pub fn reported_outcomes(
    rows: &[Execution],
    queue: Option<&DeliveryQueue>,
) -> HashMap<String, Option<String>> {
    let mut result: HashMap<_, _> = rows
        .iter()
        .map(|row| (row.id.clone(), row.delivery_outcome.clone()))
        .collect();
    let Some(queue) = queue else { return result };
    let mut unknown = Vec::new();
    for (id, value) in &result {
        if !matches!(value.as_deref(), Some("failed" | "queued")) {
            continue;
        }
        match queue.get_status(id) {
            Ok(Some(s)) if s.status == "unknown" => unknown.push(id.clone()),
            Ok(_) => {}
            Err(_) => {
                for outcome in result.values_mut() {
                    if outcome.as_deref() == Some("failed") {
                        *outcome = Some("unverified".into())
                    }
                }
                return result;
            }
        }
    }
    for id in unknown {
        result.insert(id, Some("unknown".into()));
    }
    result
}
fn last_message_outcome(
    job_id: &str,
    ledger: &Ledger,
    queue: Option<&DeliveryQueue>,
) -> Result<Option<String>> {
    let mut cursor = None;
    loop {
        let rows = ledger.list_executions(Some(job_id), 500, cursor.as_deref())?;
        for row in &rows {
            if !matches!(
                row.delivery_outcome.as_deref(),
                None | Some("suppressed" | "suppressed_acked")
            ) {
                return Ok(reported_outcomes(std::slice::from_ref(row), queue)
                    .remove(&row.id)
                    .flatten());
            }
        }
        if rows.len() < 500 {
            return Ok(None);
        }
        cursor = rows.last().map(|r| r.claimed_at.clone());
    }
}
fn clipped(s: &str, n: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(n)
        .collect()
}
pub fn previous_output_delivery_note(
    job: &Value,
    ledger: &Ledger,
    queue: Option<&DeliveryQueue>,
) -> String {
    let outcome = last_message_outcome(job["id"].as_str().unwrap_or_default(), ledger, queue)
        .ok()
        .flatten();
    let detail = clipped(job["last_delivery_error"].as_str().unwrap_or_default(), 160);
    let reason = if detail.is_empty() {
        String::new()
    } else {
        format!(" ({detail})")
    };
    match outcome.as_deref(){
Some("failed")=>format!("That output was NOT delivered: the platform refused it{reason}. The user has not seen it, so do not treat it as already reported."),
Some("not_configured")=>"That output was not delivered anywhere (the job had no delivery target). The user has not seen it.".into(),
Some("queued")=>"Delivery of that output was never confirmed; the user may not have seen it.".into(),
Some("unknown")=>"Delivery of that output is unknown. It may already have reached the user. Do not resend it solely because confirmation is missing.".into(),
Some("unverified")=>format!("Sending that output failed or was cut off{reason}, and the delivery queue could not be read to tell which. The user may not have seen it."),
_=>String::new()
}
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub platform: String,
    pub chat_id: String,
    pub thread_id: Option<String>,
}
impl Target {
    fn same(&self, other: &Self) -> bool {
        self.platform.eq_ignore_ascii_case(&other.platform)
            && self.chat_id == other.chat_id
            && self.thread_id == other.thread_id
    }
}
pub trait Routing {
    /// Resolve the normal lane (None) or a candidate lane, without failure routing.
    fn resolve(&self, job: &Value, candidate: Option<&str>) -> Vec<Target>;
    fn expand(&self, token: &str) -> Vec<String>;
}
pub fn notice_lane(router: &dyn Routing, job: &Value) -> (Option<String>, bool) {
    let refused = router.resolve(job, None);
    let lane = job["failure_deliver"].as_str().unwrap_or_default().trim();
    if lane.eq_ignore_ascii_case("local") {
        return (None, false);
    }
    let mut tokens = Vec::new();
    let mut built = lane.is_empty();
    if lane.is_empty() {
        for t in &refused {
            let p = t.platform.to_ascii_lowercase();
            if !tokens.contains(&p) {
                tokens.push(p);
            }
        }
    } else {
        for part in lane.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let expanded = router.expand(part);
            built |= expanded != [part];
            tokens.extend(expanded);
        }
    }
    tokens.retain(|part| {
        let targets = router.resolve(job, Some(part));
        !targets.is_empty()
            && !targets
                .iter()
                .any(|target| refused.iter().any(|old| old.same(target)))
    });
    ((!tokens.is_empty()).then(|| tokens.join(",")), built)
}
pub struct Incident {
    pub id: String,
    pub state: String,
    pub repeat_withheld: bool,
}
pub trait DeliveryIncidents: Routing {
    fn parked(&self, id: &str) -> bool;
    fn resolve_incidents(&mut self, job_id: &str) -> Result<()>;
    fn upsert(&mut self, job: &Value, description: &str) -> Result<Incident>;
    fn mark_alerted(&mut self, incident_id: &str) -> Result<()>;
    fn notice(&self, job: &Value, detail: &str, uncertain: bool) -> String;
    fn send_notice(&mut self, job: &mut Value, text: &str) -> Option<String>;
}
/// Suppressed notifications do not imply that the recipient saw the message.
pub fn record_delivery_result<H: DeliveryIncidents>(
    queue: &mut DeliveryQueue,
    host: &mut H,
    event: &DeliveryEvent,
    direct: bool,
) -> Result<()> {
    if event.for_failure || event.status.status == "suppressed" || !event.status.terminal() {
        return Ok(());
    }
    let job = &event.job;
    let Some(job_id) = job["id"].as_str() else {
        return Ok(());
    };
    let id = &event.status.execution_id;
    let Some(error) = event.status.delivery_error() else {
        if truthy(&job["_bot_chat_delivery_receipts"]) && host.parked(id) {
            return Ok(());
        }
        return host.resolve_incidents(job_id);
    };
    let (lane, built) = notice_lane(host, job);
    let target = match &job["deliver"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Array(a) if !a.is_empty() => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        _ => "local".into(),
    };
    let incident = host.upsert(job, &format!("output delivery to {target} failed"))?;
    let Some(lane) = lane else { return Ok(()) };
    if incident.state != "detected" && (incident.state != "alerted" || incident.repeat_withheld) {
        return Ok(());
    }
    host.mark_alerted(&incident.id)?;
    let notice_id = format!("{id}:delivery-failure");
    let content = host.notice(
        job,
        &clipped(&sanitize_persisted_error(&error), 180),
        event.status.status == "unknown",
    );
    let mut notice = job.clone();
    notice["failure_deliver"] = json!(lane);
    notice["_failure_incident_id"] = json!(incident.id);
    if built {
        notice["attach_to_session"] = json!(false)
    }
    queue.enqueue(&notice_id, &notice, &content, true)?;
    if direct {
        if let Some(mut claim) = queue.claim_next(Some(&notice_id))? {
            claim.job["execution_id"] = json!(notice_id);
            let error = host
                .send_notice(&mut claim.job, &claim.content)
                .filter(|e| !e.is_empty());
            let suppressed = truthy(&claim.job["_notification_all_targets_suppressed"]);
            if queue.finish(&claim, error.as_deref(), suppressed)? && error.is_none() && !suppressed
            {
                host.mark_alerted(&incident.id)?
            }
        }
    }
    Ok(())
}
crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        bot_chat_delivery_receipts ["_bot_chat_delivery_receipts"],
        canonical_completions || [],
        deliver || "local",
        failure_deliver || "",
        failure_incident_id ["_failure_incident_id"],
        last_status,
        name,
        notification_all_targets_suppressed ["_notification_all_targets_suppressed"],
    }
    Row {
        delivery_outcome,
        error,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Target {
        thread_id,
    }
}

crate::native::inputs::required! {
    Job {
        id,
    }
    Row {
        id,
        status,
    }
    Target {
        chat_id,
        platform,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Incident {
        state,
    }
    Latest {
        id,
    }
}

crate::native::inputs::assign! {
    Job {
        set_execution_id ["execution_id"],
        set_last_delivery_error ["last_delivery_error"],
        set_last_status ["last_status"],
    }
    NoticeJob {
        set_attach_to_session ["attach_to_session"] => false,
    }
}

crate::native::inputs::checks! {
    Job {
        has_bot_chat_delivery_receipts ["_bot_chat_delivery_receipts"] truthy,
    }
}

crate::native::inputs::normalized! {
    Job {
        failure_deliver_strip ["failure_deliver"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    struct Routes;
    impl Routing for Routes {
        fn resolve(&self, _: &Value, part: Option<&str>) -> Vec<Target> {
            vec![Target {
                platform: "Slack".into(),
                chat_id: if part == Some("home") {
                    "home"
                } else {
                    "refused"
                }
                .into(),
                thread_id: None,
            }]
        }
        fn expand(&self, token: &str) -> Vec<String> {
            if token == "all" {
                vec!["alias".into(), "home".into()]
            } else {
                vec![token.into()]
            }
        }
    }
    #[test]
    fn notification_never_returns_to_refused_alias() {
        assert_eq!(
            notice_lane(&Routes, &json!({"failure_deliver":"all"})),
            (Some("home".into()), true)
        );
        assert_eq!(
            notice_lane(&Routes, &json!({"failure_deliver":"origin"})),
            (None, false)
        );
    }
    #[test]
    fn late_result_cannot_change_newer_job() {
        let mut job =
            json!({"canonical_completions":["old","new"],"last_status":"delivery_queued"});
        assert!(!settle_job_record(&mut job, "old", Some("bad")));
        assert_eq!(job["last_status"], "delivery_queued");
        assert!(settle_job_record(&mut job, "new", None));
        assert_eq!(job["last_status"], "ok");
    }
    #[test]
    fn uncertain_output_remains_unknown_in_reports() {
        let mut queue =
            DeliveryQueue::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let mut ledger = Ledger::from_connection(Connection::open_in_memory().unwrap()).unwrap();
        let id = ledger
            .create_execution("job", "scheduler", None)
            .unwrap()
            .id;
        ledger.mark_execution_running(&id).unwrap();
        ledger
            .finish_execution(&id, true, None, Some("queued"), false)
            .unwrap();
        let mut job =
            json!({"id":"job","canonical_completions":[id],"last_status":"delivery_queued"});
        queue.enqueue(&id, &job, "text", false).unwrap();
        drop(queue.claim_next(None).unwrap().unwrap());
        queue.recover_abandoned().unwrap();
        assert!(settle_queued_delivery(&queue, &ledger, &mut job, &id, None).unwrap());
        assert_eq!(job["last_status"], "delivery_failed");
        assert!(
            previous_output_delivery_note(&job, &ledger, Some(&queue)).contains("Do not resend")
        );
    }
}
