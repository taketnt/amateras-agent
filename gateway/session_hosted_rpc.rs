//! Session-bound RPC. Writes affecting a live turn require the authority host.
use super::{
    hosted_rooms::id,
    session_contract::{AuthorityRefusal, SessionActor, SessionRef},
    session_controls::{denied, fields, invalid, text, ControlResult},
    session_hosted_transport::compact,
};
use crate::persistence::{
    authority::{
        admissions::{AdmissionRecord, AdmissionRepository, AdmissionStatus},
        bindings::local_session_id,
    },
    gateway::hosted_rooms::HostedTaskIdentity,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
fn stale() -> AuthorityRefusal {
    AuthorityRefusal::new("stale_generation")
}
fn storage() -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
fn unknown() -> AuthorityRefusal {
    AuthorityRefusal::new("unknown_execution")
}
pub fn request_id(task: &Value, generation: i64) -> String {
    format!("hosted:{}", compact(&json!([task, generation])))
}
pub fn parse_request(request: &str, room: &str) -> ControlResult<(Value, i64)> {
    let pair: (Value, i64) =
        serde_json::from_str(request.strip_prefix("hosted:").ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
    let t = &pair.0;
    fields(t, &["room_id", "task_id", "thread_id", "turn_id"])?;
    if pair.1 < 1 || t["room_id"] != room {
        return Err(invalid());
    }
    HostedTaskIdentity::new(
        room,
        text(&t["task_id"])?,
        text(&t["thread_id"])?,
        text(&t["turn_id"])?,
    )
    .map_err(|_| invalid())?;
    Ok(pair)
}
pub struct HostedRoomAuthorityRpc {
    pub target: SessionRef,
    pub principal: SessionActor,
    pub room: String,
    pub member: String,
    pub profile: String,
    pub creation_id: String,
}
struct Row {
    record: AdmissionRecord,
    task: Value,
    generation: i64,
}
impl HostedRoomAuthorityRpc {
    pub fn new(
        room: &str,
        member: &str,
        profile: &str,
        principal: SessionActor,
    ) -> ControlResult<Self> {
        for key in [room, member, profile] {
            id(key, "selector").map_err(|_| invalid())?;
        }
        let creation_id = format!(
            "hosted:{:x}",
            Sha256::digest(compact(&json!([room, member, profile])))
        );
        let target = SessionRef {
            profile_id: principal.profile_id.clone(),
            session_id: local_session_id(&principal.profile_id, &principal.subject, &creation_id).0,
        };
        principal.require(&target, "session:read")?;
        Ok(Self {
            target,
            principal,
            room: room.into(),
            member: member.into(),
            profile: profile.into(),
            creation_id,
        })
    }
    fn rows(&self, repo: &impl AdmissionRepository, pending: bool) -> ControlResult<Vec<Row>> {
        self.principal.require(&self.target, "session:read")?;
        let records = repo
            .list(&self.target.session_id, pending)
            .map_err(|_| storage())?;
        let mut out = vec![];
        for record in records {
            if record.principal_id != self.principal.subject
                || !record.request_id.starts_with("hosted:")
            {
                continue;
            }
            if record.target_session_id != self.target.session_id {
                return Err(denied());
            }
            let (task, generation) =
                parse_request(&record.request_id, &self.room).map_err(|_| storage())?;
            out.push(Row {
                record,
                task,
                generation,
            });
        }
        Ok(out)
    }
    fn terminal(&self, repo: &impl AdmissionRepository, row: &Row) -> ControlResult {
        let r = &row.record;
        if r.status != AdmissionStatus::Terminal {
            return Err(stale());
        }
        let status = match r.outcome.as_deref() {
            Some("completed") => "settled",
            Some("interrupted" | "cancelled") => "cancelled",
            _ => "failed",
        };
        let result = repo
            .settled_result(&r.admission_id, None, None)
            .map_err(|_| storage())?
            .and_then(|s| s.result);
        if status != "cancelled" && result.is_none() {
            return Err(storage());
        }
        let response = result
            .as_ref()
            .and_then(|v| v.get("final_response"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(
            json!({"status":status,"text":response,"message_id":r.admission_id,"settlement_id":r.admission_id,
            "task_id":row.task["task_id"],"execution_generation":row.generation}),
        )
    }
    /// The host must verify room ownership on every call, build the submission
    /// from attested inputs, and check the task guard in the admission transaction.
    pub fn dispatch(
        &self,
        repo: &impl AdmissionRepository,
        operation: &str,
        p: &Value,
        authorize: impl FnOnce(&Self, &str, &Value) -> ControlResult<()>,
        mut host: impl FnMut(&Self, &str, &Value) -> ControlResult,
    ) -> ControlResult {
        let cap = match operation {
            "resolve_exact" | "resume" | "results" | "history" | "info" => "session:read",
            "create" => "session:create",
            "submit" => "session:submit",
            "approve" => "session:approve",
            "interrupt" | "withdraw" | "discard" => "session:control",
            _ => return Err(invalid()),
        };
        self.principal.require(&self.target, cap)?;
        let title = format!("Group: {}", self.room);
        if !p.is_object()
            || p.get("profile")
                .is_some_and(|v| v.as_str() != Some(self.profile.as_str()))
            || p.get("source").is_some_and(|v| v != "bot_room")
            || p.get("session_id")
                .is_some_and(|v| v.as_str() != Some(self.target.session_id.as_str()))
            || p.get("title")
                .is_some_and(|v| v.as_str() != Some(title.as_str()))
        {
            return Err(denied());
        }
        authorize(self, operation, p)?;
        let generation = || {
            p["execution_generation"]
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or_else(invalid)
        };
        match operation {
            "create" | "resume" | "resolve_exact" => {
                let found = host(
                    self,
                    operation,
                    &json!({"request_id":self.creation_id,"source":"bot_room","title":title,
                    "session_id":self.target.session_id,"disabled_toolsets":["clarify"],"toolsets":["bot_room"]}),
                )?;
                if operation == "resolve_exact" && found.is_null() {
                    return Ok(Value::Null);
                }
                if found["session_id"] != self.target.session_id {
                    return Err(denied());
                }
                Ok(json!({"session_id":self.target.session_id,"title":title}))
            }
            "submit" => {
                let request = request_id(&p["task"], generation()?);
                parse_request(&request, &self.room)?;
                if self
                    .rows(repo, true)?
                    .iter()
                    .any(|r| r.record.status == AdmissionStatus::Unknown)
                {
                    return Err(unknown());
                }
                host(
                    self,
                    "submit_guarded",
                    &json!({"request_id":request,"task":p["task"],"execution_generation":generation()?,
                    "prompt":text(&p["prompt"])?,"attachments":p["attachments"],"intent":"queue"}),
                )
            }
            "results" | "history" => {
                let history = operation == "history";
                let wanted = p.get("admission_ids").filter(|v| !v.is_null());
                if let Some(ids) = wanted {
                    if !ids
                        .as_array()
                        .is_some_and(|a| a.len() <= 256 && a.iter().all(|v| text(v).is_ok()))
                    {
                        return Err(invalid());
                    }
                }
                let attempt = p
                    .get("attempt")
                    .filter(|v| !v.is_null())
                    .map(|v| format!("hosted:{}", compact(v)));
                if let Some(req) = &attempt {
                    parse_request(req, &self.room)?;
                }
                let mut receipts = vec![];
                let mut used = 0;
                for row in self.rows(repo, false)?.into_iter().rev() {
                    let r = &row.record;
                    if r.status != AdmissionStatus::Terminal
                        || attempt.as_ref().is_some_and(|v| v != &r.request_id)
                        || wanted.is_some_and(|v| {
                            !v.as_array()
                                .is_some_and(|a| a.iter().any(|i| i == r.admission_id.as_str()))
                        })
                    {
                        continue;
                    }
                    let mut receipt = self.terminal(repo, &row)?;
                    if history {
                        receipt["role"] = json!("assistant");
                        receipt["content"] = receipt["text"].clone();
                    } else {
                        if let Some(s) = receipt["text"].as_str().filter(|s| s.len() > 256 * 1024) {
                            let mut end = 256 * 1024;
                            while !s.is_char_boundary(end) {
                                end -= 1;
                            }
                            receipt["text"] = json!(&s[..end]);
                        }
                        used += compact(&receipt).len();
                        if !receipts.is_empty() && used > 384 * 1024 {
                            break;
                        }
                    }
                    receipts.push(receipt);
                }
                receipts.reverse();
                if history {
                    let mut initial = host(self, "history", &json!({}))?
                        .as_array()
                        .cloned()
                        .ok_or_else(storage)?;
                    initial.extend(receipts);
                    receipts = initial;
                }
                Ok(Value::Array(receipts))
            }
            "info" | "approve" => {
                let rows = self.rows(repo, true)?;
                let mut info = match rows.first() {
                    Some(r) => {
                        json!({"active":r.record.status!=AdmissionStatus::Unknown,"status":r.record.status.as_str(),
                        "task_id":r.task["task_id"],"execution_generation":r.generation})
                    }
                    None => {
                        json!({"active":false,"status":"idle","task_id":null,"execution_generation":null})
                    }
                };
                let snapshot = host(self, "prompts", &json!({}))?;
                let prompt = snapshot["prompts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|v| {
                        v["kind"] == "approval"
                            && (operation == "info" || v["prompt_id"] == p["request_id"])
                    });
                if operation == "approve" {
                    let prompt = prompt.ok_or_else(stale)?;
                    if !matches!(p["choice"].as_str(), Some("once" | "deny"))
                        || !prompt["choices"]
                            .as_array()
                            .is_some_and(|a| a.contains(&p["choice"]))
                    {
                        return Err(invalid());
                    }
                    return host(
                        self,
                        "respond",
                        &json!({"request_id":text(&p["request_id"])?,"choice":p["choice"],
                        "execution_generation":snapshot["execution_generation"].as_i64().ok_or_else(stale)?}),
                    );
                }
                if let Some(prompt) = prompt {
                    let mut view = prompt.clone();
                    view["request_id"] = prompt["prompt_id"].clone();
                    view["choices"] = Value::Array(
                        prompt["choices"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|v| matches!(v.as_str(), Some("once" | "deny")))
                            .cloned()
                            .collect(),
                    );
                    info["status"] = json!("waiting_for_approval");
                    info["pending_approval"] = view;
                }
                Ok(info)
            }
            "interrupt" => {
                let rows = self.rows(repo, true)?;
                let row = rows
                    .first()
                    .filter(|r| r.task["task_id"] == p["expected_task_id"])
                    .ok_or_else(stale)?;
                if row.record.status == AdmissionStatus::Unknown {
                    return Err(unknown());
                }
                host(
                    self,
                    "cancel_or_interrupt",
                    &json!({"admission_id":row.record.admission_id,"generation":row.record.generation}),
                )
            }
            "withdraw" | "discard" => {
                let expected = text(&p["expected_task_id"])?;
                let n = generation()?;
                let rows = self.rows(repo, false)?;
                let matches: Vec<_> = rows
                    .iter()
                    .filter(|r| r.generation == n && r.task["task_id"] == expected)
                    .collect();
                if operation == "withdraw" {
                    let mut withdrawn = 0;
                    for r in matches {
                        if r.record.status == AdmissionStatus::Queued
                            && host(
                                self,
                                "cancel_or_claimed",
                                &json!({"admission_id":r.record.admission_id}),
                            )?
                            .is_null()
                        {
                            withdrawn += 1
                        }
                    }
                    return Ok(json!({"withdrawn":withdrawn}));
                }
                if matches.len() != 1 {
                    return Err(stale());
                }
                let mut r = matches[0];
                let refreshed;
                if r.record.status == AdmissionStatus::Unknown {
                    host(
                        self,
                        "resolve_unknown",
                        &json!({"admission_id":r.record.admission_id,"generation":r.record.generation.ok_or_else(stale)?}),
                    )?;
                    refreshed = self.rows(repo, false)?;
                    r = refreshed
                        .iter()
                        .find(|v| v.record.admission_id == r.record.admission_id)
                        .ok_or_else(stale)?;
                }
                let mut receipt = self.terminal(repo, r)?;
                receipt["discarded"] = json!(true);
                Ok(receipt)
            }
            _ => Err(invalid()),
        }
    }
}

crate::hermes_cli::config::readers! {
    Config {
        agent,
    }
}
