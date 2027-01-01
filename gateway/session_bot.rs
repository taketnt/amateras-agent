//! Profile-bound, idempotent Bot Chat delivery. The host owns authorization and admission.
use super::{
    session_bot_mailbox::{BotResult, Mailbox, Receipt, CONFLICT, STORAGE},
    session_bot_outcome::{forgotten_reply, owner_stopped, visible_reply, OWNER_STOPPED_ERROR},
};
use serde_json::{json, Value};
pub const PIN_GRACE_SECONDS: f64 = 300.0;
pub const BOT_DM_MAX_CHARS: usize = 100_200;
pub const PRODUCER_MAX_CHARS: usize = 1024 * 1024;
pub fn delivery_id(key: &str) -> BotResult<&str> {
    if (32..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        Ok(key)
    } else {
        Err("invalid_params")
    }
}
pub fn retry_identity(key: &str) -> String {
    format!("bot:{key}:retry")
}
pub fn terminal(status: &Value) -> bool {
    matches!(status.as_str(), Some("settled" | "failed" | "cancelled"))
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecordKind {
    Legacy,
    Pin,
    Canonical,
    Refused,
}
fn nonempty(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty())
}
pub fn record_shape(key: &str, r: &Value) -> BotResult<RecordKind> {
    delivery_id(key)?;
    if r["delivery_id"] != key {
        return Err("malformed_receipt");
    }
    let status = r["status"].as_str().ok_or("malformed_receipt")?;
    if !matches!(
        status,
        "canonical" | "queued" | "claimed" | "ambiguous" | "settled" | "failed" | "cancelled"
    ) {
        return Err("malformed_receipt");
    }
    if r.get("principal_id").is_none()
        && r.get("admission_id").is_none()
        && r["owner"].is_object()
        && status != "canonical"
    {
        if r["id"] == key
            && r["created_at"].is_i64()
            && r.get("sequence").is_none_or(Value::is_i64)
            && ["profile_home", "session_id", "lease_id", "live_session_id"]
                .iter()
                .all(|k| nonempty(&r["owner"][*k]))
        {
            return Ok(RecordKind::Legacy);
        }
        return Err("malformed_receipt");
    }
    if !r["message"].is_string()
        || ["principal_id", "session_id", "profile_home"]
            .iter()
            .any(|k| !nonempty(&r[*k]))
    {
        return Err("malformed_receipt");
    }
    if nonempty(&r["admission_id"]) {
        return Ok(RecordKind::Canonical);
    }
    if r.get("admission_id").is_none() {
        if status == "failed" && r["refused"] == true {
            return Ok(RecordKind::Refused);
        }
        if status == "ambiguous" && r.get("refused").is_none() {
            return Ok(RecordKind::Pin);
        }
    }
    Err("malformed_receipt")
}
pub struct Actor<'a> {
    pub profile: &'a str,
    pub subject: &'a str,
    pub submit: bool,
    pub operator: bool,
}
pub struct Admission {
    pub id: String,
    pub session_id: String,
    pub status: String,
    pub outcome: Option<String>,
    pub generation: u64,
    pub result: Option<Value>,
    pub retry_allowed: bool,
    pub message_tokens: Option<u64>,
}
pub trait DeliveryAuthority {
    fn profile(&self) -> &str;
    fn profile_home(&self) -> &str;
    fn profile_alias(&self) -> Option<&str> {
        None
    }
    fn serving(&self) -> bool;
    fn authorize(&self, actor: &Actor<'_>, session_id: &str) -> BotResult<()>;
    fn target(&self, actor: &Actor<'_>) -> BotResult<String>;
    fn admission(&self, session: &str, request: &str) -> BotResult<Option<Admission>>;
    fn retired_or_missing(&self, session: &str) -> BotResult<bool>;
    /// Admit only the supplied request id and session. Must be idempotent under the host epoch fence.
    fn admit(
        &mut self,
        actor: &Actor<'_>,
        session: &str,
        request: &str,
        event: &Value,
    ) -> BotResult<Admission>;
    fn retry_permitted(&self, _actor: &Actor<'_>, _session: &str) -> BotResult<bool> {
        Ok(false)
    }
}
pub fn check_actor(
    store: &Mailbox<'_>,
    authority: &dyn DeliveryAuthority,
    actor: &Actor<'_>,
    params: &Value,
) -> BotResult<()> {
    if !authority.serving() {
        return Err("runtime_draining");
    }
    let profile = params["profile"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("profile_mismatch")?;
    if actor.profile != authority.profile()
        || store.home() != authority.profile_home()
        || (profile != authority.profile() && Some(profile) != authority.profile_alias())
    {
        return Err("profile_mismatch");
    }
    if !actor.submit || actor.subject.is_empty() {
        return Err("permission_denied");
    }
    Ok(())
}
fn normalize_author(author: &Value) -> BotResult<Value> {
    if author.is_null() {
        return Ok(Value::Null);
    }
    let clean = |k: &str| {
        author[k]
            .as_str()
            .map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>())
            .map(|s| s.trim().chars().take(200).collect::<String>())
            .filter(|s| !s.is_empty())
    };
    let mut id = clean("id");
    let name = clean("name");
    if id.is_none() && name.is_none() {
        return Err("invalid_params");
    }
    if let (Some(origin), Some(raw)) = (clean("origin"), id.as_deref()) {
        if raw.starts_with("bot:") && !raw.contains('/') {
            id = Some(
                format!("bot:{origin}/{}", &raw[4..])
                    .chars()
                    .take(200)
                    .collect(),
            );
        }
    }
    let bot = author["is_bot"] == true
        || author["is_bot"].as_i64().is_some_and(|n| n != 0)
        || author["is_bot"].as_str().is_some_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes" | "on"
            )
        });
    let mut out = json!({"id":id,"name":name,"is_bot":bot});
    if let Some(h) = author["hops"].as_u64().filter(|h| (1..=1000).contains(h)) {
        out["hops"] = json!(h);
    }
    Ok(out)
}
pub fn delivery_params(actor: &Actor<'_>, params: &Value) -> BotResult<Value> {
    if !params.as_object().is_some_and(|m| {
        m.keys().all(|k| {
            matches!(
                k.as_str(),
                "id" | "profile"
                    | "message"
                    | "session_id"
                    | "author"
                    | "notification_category"
                    | "presentation"
            )
        })
    }) {
        return Err("invalid_params");
    }
    let key = delivery_id(params["id"].as_str().ok_or("invalid_params")?)?;
    let message = params["message"].as_str().ok_or("invalid_params")?;
    let author = normalize_author(&params["author"])?;
    let limit = if author.is_null() {
        PRODUCER_MAX_CHARS
    } else {
        BOT_DM_MAX_CHARS
    };
    if message.trim().is_empty() || message.chars().count() > limit {
        return Err("invalid_params");
    }
    if params
        .get("notification_category")
        .is_some_and(|v| !matches!(v.as_str(), Some("result" | "diagnostic")))
        || params
            .get("presentation")
            .is_some_and(|v| !matches!(v.as_str(), Some("user" | "notice")))
        || (params["presentation"] == "notice" && (!actor.operator || !author.is_null()))
    {
        return Err("invalid_params");
    }
    let mut r = json!({"delivery_id":key,"message":message,"principal_id":actor.subject,"status":"ambiguous"});
    if !author.is_null() {
        r["author"] = author;
    }
    if actor.operator {
        r["operator"] = json!(true);
    }
    if params["notification_category"] == "diagnostic" {
        r["notification_category"] = json!("diagnostic");
    }
    if params["presentation"].is_string() {
        r["presentation"] = params["presentation"].clone();
    }
    Ok(r)
}
pub fn require_same_delivery(record: &Value, expected: &Value) -> BotResult<()> {
    if [
        "principal_id",
        "message",
        "author",
        "notification_category",
        "presentation",
    ]
    .iter()
    .any(|k| record[*k] != expected[*k])
    {
        return Err(CONFLICT);
    }
    Ok(())
}
pub fn retry_eligible(record: &Value, admission: &Admission) -> bool {
    if !record["retry"]["refused"].is_null()
        || nonempty(&record["retry_admission_id"])
        || !admission.retry_allowed
        || admission.status != "terminal"
        || admission.outcome.as_deref() != Some("failed")
    {
        return false;
    }
    let Some(result) = admission.result.as_ref().filter(|v| v["failed"] == true) else {
        return false;
    };
    if owner_stopped(result) {
        return false;
    }
    match result["context_length"].as_u64() {
        Some(n) if n > 0 => admission.message_tokens.is_some_and(|size| size < n),
        _ => true,
    }
}
pub fn current_admission(
    host: &dyn DeliveryAuthority,
    record: &Value,
) -> BotResult<Option<Admission>> {
    let key = delivery_id(record["delivery_id"].as_str().ok_or("malformed_receipt")?)?;
    let session = record["session_id"].as_str().ok_or("malformed_receipt")?;
    let retry = host.admission(session, &retry_identity(key))?;
    let is_retry = retry.is_some();
    let row = if is_retry {
        retry
    } else {
        if nonempty(&record["retry_admission_id"]) {
            return Err(STORAGE);
        }
        host.admission(session, &format!("bot:{key}"))?
    };
    if let Some(a) = &row {
        if a.session_id != session || a.id.is_empty() {
            return Err(CONFLICT);
        }
        if (!is_retry && record["admission_id"] != a.id.as_str())
            || (is_retry
                && (record["retry"]["identity"] != retry_identity(key).as_str()
                    || (nonempty(&record["retry_admission_id"])
                        && record["retry_admission_id"] != a.id.as_str())))
        {
            return Err(CONFLICT);
        }
    }
    Ok(row)
}
pub fn delivery_result(record: &Value, a: &Admission) -> BotResult<Value> {
    if a.id.is_empty() || record["session_id"] != a.session_id.as_str() {
        return Err(CONFLICT);
    }
    let retry = record["admission_id"] != a.id.as_str();
    if retry && record["retry"]["refused"] == "cancelled" {
        return Err(CONFLICT);
    }
    let mut result = record.clone();
    if retry {
        result["retry_admission_id"] = json!(a.id);
    }
    let mut status = match a.status.as_str() {
        "queued" => "queued",
        "started" => "claimed",
        "unknown" => "ambiguous",
        "terminal" => match a.outcome.as_deref() {
            Some("cancelled") => "cancelled",
            Some("rejected" | "failed") => "failed",
            _ => "ambiguous",
        },
        _ => return Err(STORAGE),
    };
    let mut reply = String::new();
    if let Some(saved) = &a.result {
        if a.status != "terminal" {
            return Err(STORAGE);
        }
        status = match a.outcome.as_deref() {
            Some("completed") => "settled",
            Some("interrupted") if !owner_stopped(saved) => "cancelled",
            _ => "failed",
        };
        if status == "settled" {
            let text = saved["final_response"].as_str().unwrap_or("");
            reply = visible_reply(text).into();
            if reply.is_empty() {
                reply = forgotten_reply(saved, record).unwrap_or_default();
            }
        }
    }
    if status == "failed" {
        if !retry && record["retry"]["refused"] == "cancelled" {
            status = "cancelled";
        } else if !retry && retry_eligible(record, a) {
            status = "claimed";
        } else {
            let stopped = a.result.as_ref().is_some_and(owner_stopped);
            result["error"] = json!(if stopped {
                OWNER_STOPPED_ERROR
            } else {
                "Bot Chat delivery failed"
            });
            result["reason"] = json!(a
                .result
                .as_ref()
                .and_then(|v| v["failure_reason"].as_str())
                .unwrap_or("unknown"));
        }
    }
    result["status"] = json!(status);
    result["reply"] = json!(reply);
    Ok(result)
}
fn public_receipt(r: &Value) -> Value {
    let mut out = json!({});
    for k in [
        "status",
        "refused",
        "delivery_id",
        "profile_home",
        "session_id",
        "message",
        "reply",
        "admission_id",
        "retry_admission_id",
        "error",
        "reason",
    ] {
        if let Some(v) = r.get(k) {
            out[k] = v.clone();
        }
    }
    out
}
pub fn refresh_receipt(
    store: &Mailbox<'_>,
    host: &dyn DeliveryAuthority,
    key: &str,
    now: f64,
) -> BotResult<Receipt> {
    if host.profile_home() != store.home() {
        return Err("profile_mismatch");
    }
    let old = store.read_receipt(key)?.ok_or("not_found")?;
    if terminal(&old.value["status"]) {
        return Ok(old);
    }
    if record_shape(key, &old.value)? != RecordKind::Canonical {
        return Err("unknown_execution");
    }
    let next = if let Some(a) = current_admission(host, &old.value)? {
        delivery_result(&old.value, &a)?
    } else if host.retired_or_missing(old.value["session_id"].as_str().ok_or(CONFLICT)?)? {
        let mut lost = old.value.clone();
        lost["status"] = json!("ambiguous");
        lost
    } else {
        return Err(STORAGE);
    };
    store.write_receipt(&next, old.revision, now)
}
fn event(record: &Value, request: &str) -> Value {
    let mut metadata = json!({"gateway_session_id":record["session_id"]});
    for k in ["notification_category", "presentation"] {
        if let Some(v) = record.get(k) {
            metadata[k] = v.clone();
        }
    }
    if let Some(author) = record.get("author") {
        metadata["turn_author"] = author.clone();
    }
    json!({"message_id":request,"text":record["message"],"internal":true,"metadata":metadata})
}
fn existing(
    store: &Mailbox<'_>,
    host: &dyn DeliveryAuthority,
    actor: &Actor<'_>,
    expected: &Value,
    now: f64,
) -> BotResult<Option<Value>> {
    let key = expected["delivery_id"].as_str().ok_or(CONFLICT)?;
    let Some(row) = store.read_receipt(key)? else {
        return Ok(None);
    };
    require_same_delivery(&row.value, expected)?;
    let session = row.value["session_id"].as_str().ok_or(CONFLICT)?;
    host.authorize(actor, session)?;
    if terminal(&row.value["status"]) {
        return Ok(Some(public_receipt(&row.value)));
    }
    if record_shape(key, &row.value)? != RecordKind::Canonical {
        return Err("unknown_execution");
    }
    let current = refresh_receipt(store, host, key, now)?;
    require_same_delivery(&current.value, expected)?;
    Ok(Some(public_receipt(&current.value)))
}
pub fn deliver(
    store: &Mailbox<'_>,
    host: &mut dyn DeliveryAuthority,
    actor: &Actor<'_>,
    params: &Value,
    now: f64,
) -> BotResult<Value> {
    check_actor(store, host, actor, params)?;
    let mut r = delivery_params(actor, params)?;
    if let Some(reply) = existing(store, host, actor, &r, now)? {
        return Ok(reply);
    }
    let session = host.target(actor)?;
    host.authorize(actor, &session)?;
    if params
        .get("session_id")
        .is_some_and(|s| s != session.as_str())
    {
        return Err(CONFLICT);
    }
    r["session_id"] = json!(session);
    r["profile_home"] = json!(store.home());
    let key = params["id"].as_str().ok_or(CONFLICT)?;
    let request = format!("bot:{key}");
    let pin = store.write_receipt(&r, 0, now)?;
    let admission = match host.admit(actor, &session, &request, &event(&r, &request)) {
        Ok(a) => a,
        Err(err) => {
            if host.admission(&session, &request)?.is_none() {
                if matches!(
                    err,
                    "queue_full"
                        | "runtime_draining"
                        | "runtime_retired"
                        | "stale_epoch"
                        | "stale_generation"
                        | "runtime_coordination_required"
                        | "session_busy"
                        | "not_found"
                ) {
                    store.withdraw_pin(key, pin.revision)?;
                } else if err != STORAGE {
                    store.refuse_pin(key, pin.revision, now)?;
                }
            }
            return Err(err);
        }
    };
    r["admission_id"] = json!(admission.id);
    let next = delivery_result(&r, &admission)?;
    Ok(public_receipt(
        &store.write_receipt(&next, pin.revision, now)?.value,
    ))
}
/// A retry is a separate, explicitly authorized operation. Refresh never starts one.
pub fn retry_delivery(
    store: &Mailbox<'_>,
    host: &mut dyn DeliveryAuthority,
    actor: &Actor<'_>,
    params: &Value,
    now: f64,
) -> BotResult<Value> {
    check_actor(store, host, actor, params)?;
    let expected = delivery_params(actor, params)?;
    let key = params["id"].as_str().ok_or(CONFLICT)?;
    let row = store.read_receipt(key)?.ok_or("not_found")?;
    require_same_delivery(&row.value, &expected)?;
    let mut r = row.value;
    let session = r["session_id"].as_str().ok_or(CONFLICT)?.to_owned();
    host.authorize(actor, &session)?;
    if host.target(actor)? != session
        || terminal(&r["status"])
        || !r["retry"].is_null()
        || !host.retry_permitted(actor, &session)?
    {
        return Err(CONFLICT);
    }
    let first = current_admission(host, &r)?.ok_or(STORAGE)?;
    if !retry_eligible(&r, &first) {
        return Err(CONFLICT);
    }
    let identity = retry_identity(key);
    r["retry"] = json!({"identity":identity});
    r["status"] = json!("queued");
    r["reply"] = json!("");
    let pin = store.write_receipt(&r, row.revision, now)?;
    let admission = host.admit(actor, &session, &identity, &event(&r, &identity))?;
    let next = delivery_result(&r, &admission)?;
    Ok(public_receipt(
        &store.write_receipt(&next, pin.revision, now)?.value,
    ))
}
pub fn settle(
    store: &Mailbox<'_>,
    host: &dyn DeliveryAuthority,
    actor: &Actor<'_>,
    params: &Value,
    now: f64,
) -> BotResult<Value> {
    check_actor(store, host, actor, params)?;
    let mut r = delivery_params(actor, params)?;
    if let Some(answer) = existing(store, host, actor, &r, now)? {
        return Ok(answer);
    }
    let session = host.target(actor)?;
    host.authorize(actor, &session)?;
    if params
        .get("session_id")
        .is_some_and(|v| v != session.as_str())
    {
        return Err(CONFLICT);
    }
    let key = params["id"].as_str().ok_or(CONFLICT)?;
    if host.admission(&session, &format!("bot:{key}"))?.is_some() {
        return Err("unknown_execution");
    }
    r["session_id"] = json!(session);
    r["profile_home"] = json!(store.home());
    r["status"] = json!("failed");
    r["refused"] = json!(true);
    r["reply"] = json!("");
    r["reason"] = json!("runtime_coordination_required");
    r["error"] = json!("Settled as not sent after a session-writer refusal");
    Ok(public_receipt(&store.write_receipt(&r, 0, now)?.value))
}
pub fn recover_bot_deliveries(
    store: &Mailbox<'_>,
    host: &dyn DeliveryAuthority,
    now: f64,
) -> BotResult<Vec<Receipt>> {
    if store.home() != host.profile_home() {
        return Err("profile_mismatch");
    }
    let mut out = vec![];
    for row in store.scan_receipts()?.0 {
        let key = row.value["delivery_id"].as_str().ok_or(CONFLICT)?;
        match record_shape(key, &row.value)? {
            RecordKind::Pin => {
                let session = row.value["session_id"].as_str().ok_or(CONFLICT)?;
                if let Some(a) = host.admission(session, &format!("bot:{key}"))? {
                    let mut r = row.value.clone();
                    r["admission_id"] = json!(a.id);
                    out.push(store.write_receipt(&delivery_result(&r, &a)?, row.revision, now)?);
                } else if now - row.updated >= PIN_GRACE_SECONDS
                    && !host.retired_or_missing(session)?
                {
                    if row.value["owner"].is_object() {
                        out.push(store.requeue_pin(key, row.revision, now)?);
                    } else {
                        store.withdraw_pin(key, row.revision)?;
                    }
                }
            }
            RecordKind::Canonical if !terminal(&row.value["status"]) => {
                out.push(refresh_receipt(store, host, key, now)?)
            }
            _ => out.push(row),
        }
    }
    Ok(out)
}

crate::native::inputs::fields! {
    Params {
        agents,
        desktop,
        error => "",
        id,
        message,
        presentation,
        profile,
        reason => "",
        reply => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        admission_id,
        created_at,
        delivery_id,
        error || "Bot Chat delivery failed",
        message,
        notification_category => "result",
        operator,
        profile_home,
        reason,
        refused,
        reply => "",
        retry || {},
        retry_admission_id,
        session_id,
        status,
    }
    Row {
        chat_id || "",
        source,
        user_id,
    }
}

crate::native::inputs::required! {
    Answer {
        session_id,
    }
    Candidate {
        id,
    }
    Fallback {
        status,
    }
    Owner {
        profile_home,
        session_id,
    }
    Record {
        admission_id,
        delivery_id,
        message,
        owner,
        principal_id,
        profile_home,
        reason,
        session_id,
        status,
    }
    Ref {
        session_id,
    }
    Result {
        status,
    }
    Row {
        id,
    }
    Saved {
        result,
    }
    Tip {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Record {
        admission_id ["admission_id"],
        owner ["owner"],
        principal_id ["principal_id"],
        refused ["refused"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Record {
        admission_id_or_refused ["admission_id", "refused"],
    }
    Saved {
        error_or_final_response ["error", "final_response"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Candidate {
        chat_id || "",
    }
    Fallback {
        status,
    }
    Notification {
        notification_category => "result",
        presentation,
    }
    Saved {
        error,
        failure_reason,
        final_response || "Bot Chat delivery failed",
        retry,
    }
}

crate::native::inputs::edits! {
    Params {
        pop_follow_profile_config remove ["follow_profile_config"],
    }
}

crate::native::inputs::assign! {
    Record {
        set_operator ["operator"] => true,
        set_retry ["retry"],
    }
    Result {
        set_status ["status"] => "claimed",
    }
}

crate::native::inputs::checks! {
    Notification {
        presentation_is_notice ["presentation"] eq => "notice",
    }
    Record {
        has_admission_id ["admission_id"] truthy,
        refused_is_true ["refused"] eq => true,
        status_is_ambiguous ["status"] eq => "ambiguous",
        status_is_canonical ["status"] eq => "canonical",
        status_is_not_failed ["status"] ne => "failed",
    }
    Row {
        source_is_desktop ["source"] eq => "desktop",
    }
}
