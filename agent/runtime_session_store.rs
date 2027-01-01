//! Assignment-scoped worker persistence. An injected local owner supplies durable storage.
//! Opening a store never sends a receipt. Outstanding requests require explicit retry.
use serde_json::{json, Value};
pub const RECEIPT_PAYLOAD_MAX_BYTES: usize = 64 * 1024 * 1024;
pub const RECEIPT_RECOVERY_S: u64 = 180;
pub const MAX_OUTBOX_BYTES: usize = 3 * RECEIPT_PAYLOAD_MAX_BYTES + (1 << 20);
pub type WorkerResult<T> = Result<T, &'static str>;
/// The host must hold an exclusive private outbox lock for the lifetime of this
/// handle, replace the journal atomically, and deduplicate by assignment and sequence.
/// An ambiguous commit must never be reported as a definitive refusal.
pub trait LocalOwner {
    fn load(&mut self) -> WorkerResult<Option<Value>>;
    fn save(&mut self, journal: &Value) -> WorkerResult<()>;
    fn persist(&mut self, scope: &Value, entry: &Value) -> WorkerResult<Value>;
    fn successor_epoch(&self) -> Option<u64> {
        None
    }
    fn close(&mut self);
}
pub fn apply_row_annotations(messages: &mut [Value], annotations: &[Value]) -> WorkerResult<()> {
    if messages.len() != annotations.len()
        || !messages.iter().chain(annotations).all(Value::is_object)
    {
        return Err("invalid_annotations");
    }
    for (msg, patch) in messages.iter_mut().zip(annotations) {
        let row = msg.as_object_mut().ok_or("invalid_message")?;
        for (k, v) in patch.as_object().ok_or("invalid_annotation")? {
            if v.is_null() {
                row.remove(k);
            } else {
                row.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(())
}
pub fn flight_budget_s(payload: &Value) -> f64 {
    RECEIPT_RECOVERY_S as f64 + payload.to_string().len() as f64 / 32768.0
}
pub struct RuntimeSessionStore<H: LocalOwner> {
    pub(super) host: H,
    journal: Value,
    flags: Value,
    closed: bool,
}
impl<H: LocalOwner> RuntimeSessionStore<H> {
    pub fn open(mut host: H, scope: Value, adopted: &Value) -> WorkerResult<Self> {
        if scope["session_id"].as_str().is_none_or(str::is_empty)
            || scope["execution_id"].as_str().is_none_or(str::is_empty)
            || !scope["generation"].is_u64()
            || !scope["epoch"].is_u64()
        {
            return Err("invalid_scope");
        }
        let mut journal = host
            .load()?
            .unwrap_or_else(|| json!({"scope":scope,"next_sequence":1,"pending":[]}));
        let pending = journal["pending"].as_array().ok_or("invalid_outbox")?;
        let next = journal["next_sequence"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or("invalid_sequence")?;
        if pending.len() > 1
            || pending.first().is_some_and(|e| {
                next == 1
                    || e["sequence"] != next - 1
                    || !e["payload"].is_object()
                    || !e["operation"].is_string()
            })
        {
            return Err("invalid_outbox");
        }
        if journal["scope"] != scope {
            let old = &journal["scope"];
            let mut expected = scope.clone();
            expected["epoch"] = old["epoch"].clone();
            if old != &expected
                || !old["epoch"].is_u64()
                || old["epoch"].as_u64() > scope["epoch"].as_u64()
                || !Self::matches_owner(&scope, adopted)
            {
                return Err("outbox_scope_mismatch");
            }
            journal["scope"] = scope;
        }
        if journal.to_string().len() > MAX_OUTBOX_BYTES {
            return Err("outbox_full");
        }
        host.save(&journal)?;
        Ok(Self {
            host,
            journal,
            flags: adopted.clone(),
            closed: false,
        })
    }
    fn matches_owner(scope: &Value, owner: &Value) -> bool {
        owner["status"] == "running"
            && owner["owner_epoch"] == scope["epoch"]
            && ["execution_id", "generation", "session_id"]
                .iter()
                .all(|k| owner[*k] == scope[*k])
    }
    pub fn adopt(&mut self, owner: &Value) -> WorkerResult<()> {
        let mut journal = self.journal.clone();
        journal["scope"]["epoch"] = owner["owner_epoch"].clone();
        if self.closed
            || !owner["owner_epoch"].is_u64()
            || !Self::matches_owner(&journal["scope"], owner)
            || owner["owner_epoch"].as_u64() < self.scope()["epoch"].as_u64()
        {
            return Err("outbox_scope_mismatch");
        }
        self.host.save(&journal)?;
        self.journal = journal;
        self.flags = owner.clone();
        Ok(())
    }
    pub(super) fn scope(&self) -> &Value {
        &self.journal["scope"]
    }
    pub fn session_id(&self) -> &str {
        self.scope()["session_id"].as_str().unwrap_or_default()
    }
    pub(super) fn check(&self, sid: &str) -> WorkerResult<()> {
        if self.closed {
            Err("outbox_closed")
        } else if sid != self.session_id() {
            Err("permission_denied")
        } else {
            Ok(())
        }
    }
    pub(super) fn supports(&self, key: &str) -> bool {
        self.flags[key] == true
            && self
                .host
                .successor_epoch()
                .is_none_or(|n| self.scope()["epoch"] == n)
    }
    pub fn owner_takes_turn_clock(&self) -> bool {
        self.supports("turn_clock")
    }
    pub fn owner_takes_compaction_prompt(&self) -> bool {
        self.supports("compaction_prompt")
    }
    pub fn has_pending(&self) -> bool {
        self.journal["pending"].get(0).is_some()
    }
    fn verify_entry(&self, entry: &Value) -> WorkerResult<()> {
        let p = &entry["payload"];
        if p.to_string().len() > RECEIPT_PAYLOAD_MAX_BYTES {
            return Err("outbox_full");
        }
        match entry["operation"].as_str() {
            Some("delegation.dispatch")
                if !self.supports("dispatch_receipts")
                    && (p.get("refusal_receipt").is_some() || p.get("siblings").is_some()) =>
            {
                Err("unsupported_producer")
            }
            Some("compression.publish")
                if !self.supports("publish_excluded_tail_ids")
                    && (p.get("excluded_tail_ids").is_some()
                        || p.get("excluded_tail_uids").is_some()) =>
            {
                Err("unsupported_producer")
            }
            _ => Ok(()),
        }
    }
    pub(super) fn apply(&mut self, op: &str, mut payload: Value) -> WorkerResult<Value> {
        if self.closed {
            return Err("outbox_closed");
        }
        if self.has_pending() {
            return Err("pending_receipt");
        }
        if op == "delegation.dispatch" && self.supports("dispatch_receipts") {
            payload["refusal_receipt"] = json!(true)
        }
        let seq = self.journal["next_sequence"]
            .as_u64()
            .ok_or("invalid_sequence")?;
        let entry = json!({"sequence":seq,"operation":op,"payload":payload});
        self.verify_entry(&entry)?;
        let mut candidate = self.journal.clone();
        candidate["pending"] = json!([entry]);
        candidate["next_sequence"] = json!(seq.checked_add(1).ok_or("sequence_overflow")?);
        if candidate.to_string().len() > MAX_OUTBOX_BYTES {
            return Err("outbox_full");
        }
        self.host.save(&candidate)?;
        self.journal = candidate;
        self.retry_pending()?.ok_or("missing_receipt")
    }
    pub fn retry_pending(&mut self) -> WorkerResult<Option<Value>> {
        if self.closed {
            return Err("outbox_closed");
        }
        if !self.has_pending() {
            return Ok(None);
        }
        let mut entry = self.journal["pending"][0].clone();
        self.verify_entry(&entry)?;
        let mut response = self.host.persist(&self.journal["scope"], &entry);
        if response == Err("invalid_params")
            && entry["operation"] == "session.activity"
            && entry["payload"].get("turn_started_at").is_some()
            && !self.owner_takes_turn_clock()
        {
            entry["payload"]
                .as_object_mut()
                .ok_or("invalid_payload")?
                .remove("turn_started_at");
            let mut revised = self.journal.clone();
            revised["pending"] = json!([entry]);
            self.host.save(&revised)?;
            self.journal = revised;
            response = self.host.persist(&self.journal["scope"], &entry);
        }
        let mut candidate = self.journal.clone();
        candidate["pending"] = json!([]);
        if response == Err("receipt_result_too_large") {
            candidate["next_sequence"] = entry["sequence"].clone();
            self.host.save(&candidate)?;
            self.journal = candidate;
            return Err("receipt_result_too_large");
        }
        let mut result = response?;
        if !result.is_object() {
            return Err("invalid_receipt");
        }
        if let Some(a) = result.get("worker_assignment").filter(|v| !v.is_null()) {
            if a["parent"] != self.session_id()
                || a["session_id"].as_str().is_none_or(str::is_empty)
            {
                return Err("outbox_scope_mismatch");
            }
            candidate["scope"]["session_id"] = a["session_id"].clone();
        }
        if entry["operation"] == "receipt.annotations" && result.get("annotation_pages").is_some() {
            return Err("nested_annotation_pages");
        }
        self.host.save(&candidate)?;
        self.journal = candidate;
        if let Some(pages) = result.get("annotation_pages") {
            let pages = pages
                .as_u64()
                .filter(|n| *n <= 65536)
                .ok_or("invalid_pages")?;
            let mut rows = Vec::new();
            for page in 0..pages {
                let batch = self.apply(
                    "receipt.annotations",
                    json!({"sequence":entry["sequence"],"page":page}),
                )?;
                rows.extend(
                    batch["annotations"]
                        .as_array()
                        .ok_or("invalid_annotations")?
                        .iter()
                        .cloned(),
                );
            }
            if result["annotation_count"] != rows.len() as u64 {
                return Err("annotation_pages_incomplete");
            }
            let map = result.as_object_mut().ok_or("invalid_receipt")?;
            map.remove("annotation_pages");
            map.remove("annotation_count");
            map.insert("annotations".into(), Value::Array(rows));
        }
        Ok(Some(result))
    }
    pub fn append_messages_batch(
        &mut self,
        sid: &str,
        messages: &mut [Value],
        holder: Option<&str>,
    ) -> WorkerResult<u64> {
        self.check(sid)?;
        let result = self.apply(
            "transcript.append",
            json!({"messages":messages,"turn_lease_holder":holder}),
        )?;
        apply_row_annotations(
            messages,
            result["annotations"]
                .as_array()
                .ok_or("missing_annotations")?,
        )?;
        result["count"].as_u64().ok_or("missing_count")
    }
    pub fn get_session(&mut self, sid: &str) -> WorkerResult<Value> {
        if sid != self.session_id() {
            let allowed = self.apply("compression.lineage", json!({"target":self.session_id()}))?;
            if !allowed["readable_ids"]
                .as_array()
                .is_some_and(|a| a.iter().any(|s| s == sid))
            {
                return Err("permission_denied");
            }
        }
        Ok(self.apply("compression.context", json!({"target":sid}))?["session"].clone())
    }
    pub(super) fn value(&mut self, sid: &str, op: &str, payload: Value) -> WorkerResult<Value> {
        self.check(sid)?;
        let receipt = self.apply(op, payload)?;
        if receipt["error"].as_str().is_some_and(|s| !s.is_empty()) {
            return Err("owner_refused");
        }
        receipt.get("value").cloned().ok_or("missing_result")
    }
    pub fn turn_lease(
        &mut self,
        sid: &str,
        holder: &str,
        ttl: f64,
        renew: bool,
    ) -> WorkerResult<Value> {
        if holder.is_empty() || !ttl.is_finite() || ttl <= 0.0 {
            return Err("invalid_lease");
        }
        self.value(
            sid,
            if renew { "turn.renew" } else { "turn.acquire" },
            json!({"holder":holder,"ttl_seconds":ttl}),
        )
    }
    pub fn release_session_turn_lease(&mut self, sid: &str, holder: &str) -> WorkerResult<()> {
        self.check(sid)?;
        self.apply("turn.cleanup", json!({"target":sid,"holder":holder}))?;
        Ok(())
    }
    pub fn record_tool_dispatch(&mut self, sid: &str, id: &str, name: &str) -> WorkerResult<Value> {
        self.check(sid)?;
        Ok(
            self.apply("tool.dispatch", json!({"tool_call_id":id,"tool_name":name}))?
                ["tool_dispatch"]
                .clone(),
        )
    }
    pub fn finish(&mut self) -> WorkerResult<Value> {
        self.apply("execution.finish", json!({}))
    }
    pub fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            self.host.close()
        }
    }
}
impl<H: LocalOwner> Drop for RuntimeSessionStore<H> {
    fn drop(&mut self) {
        self.close()
    }
}

crate::native::failure::named! {
    WorkerPersistenceError: ["RuntimeError", "Exception"],
    WorkerRPCRefused: ["WorkerPersistenceError", "RuntimeError", "Exception"],
    WorkerOwnerUnavailable: ["WorkerPersistenceError", "RuntimeError", "Exception"],
    WorkerReceiptTimeout: ["TimeoutError", "OSError", "Exception"],
    WorkerOwnerChanged: ["WorkerPersistenceError", "RuntimeError", "Exception"],
}

pub fn matches_capacity_releasable(value: &str) -> bool {
    matches!(value, "compression.archive")
}

crate::native::inputs::fields! {
    Params {
        pid,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        annotation_count,
    }
    Row {
        compression_failure_cooldown_until,
        compression_failure_error,
    }
    State {
        in_flight,
    }
}

pub const OWNER_REPLY_MAX_BYTES: usize = 384 * 1024 * 1024;
pub const RECOVERY_REDIAL_PAUSE_S: f64 = 1.0;
pub const RPC_REPLY_MARGIN_S: f64 = 15.0;
pub const IN_FLIGHT_COMMIT_BYTES_PER_S: usize = 32 * 1024;
pub const IN_FLIGHT_POLL_S: f64 = 5.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        pid,
    }
    Frame {
        id,
    }
}

crate::native::inputs::required! {
    Adopted {
        owner_epoch,
    }
    Candidate {
        pending,
        scope,
    }
    Entry {
        operation,
        payload,
        sequence,
    }
    Journal {
        next_sequence,
        pending,
        scope,
    }
    New {
        epoch,
        session_id,
    }
    Old {
        epoch,
        session_id,
    }
    Refused {
        operation,
        sequence,
    }
    Response {
        error,
        result,
    }
    Result {
        annotation_pages,
        annotations,
        count,
    }
    Row {
        cooldown_until,
    }
    Scope {
        session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        excluded_tail_ids ["excluded_tail_ids"],
        excluded_tail_uids ["excluded_tail_uids"],
        refusal_receipt ["refusal_receipt"],
        siblings ["siblings"],
    }
    Response {
        error ["error"],
    }
    Result {
        annotation_pages ["annotation_pages"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Adopted {
        compaction_prompt,
        dispatch_receipts,
        execution_id,
        generation,
        owner_epoch,
        publish_excluded_tail_ids,
        session_id,
        status,
        turn_clock,
    }
    New {
        epoch,
        execution_id,
        generation,
        session_id,
    }
    Old {
        epoch,
    }
}

crate::native::inputs::checks! {
    Adopted {
        compaction_prompt_is_true ["compaction_prompt"] eq => true,
        dispatch_receipts_is_true ["dispatch_receipts"] eq => true,
        publish_excluded_tail_ids_is_true ["publish_excluded_tail_ids"] eq => true,
        status_is_not_running ["status"] ne => "running",
        turn_clock_is_true ["turn_clock"] eq => true,
    }
    State {
        in_flight_is_true ["in_flight"] eq => true,
    }
}
