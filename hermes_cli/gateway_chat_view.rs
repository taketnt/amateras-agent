//! Session-scoped event rendering. The host controls polling and terminal I/O.
use super::gateway_client::{GatewayClient, Transport};
use super::gateway_mutations::PreparedMutations;
use super::{gateway_queue::Queue, gateway_replay_gap};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn clean(text: &str) -> String {
    crate::utils::text::strip_ansi(text).chars().map(|c| {
        if (c.is_control() && c != '\n') || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
            ' '
        } else { c }
    }).collect()
}

pub fn pending_lines(pending: &[Value], interactive: bool) -> Vec<String> {
    let mut lines = vec![];
    for (status, label) in [("unknown", "lost turn"), ("queued", "queued message")] {
        let rows: Vec<_> = pending.iter().filter(|r| r["status"] == status).collect();
        if rows.is_empty() {
            continue;
        }
        if status == "unknown" {
            lines.push("Chat paused. Some turns may have run. Check before discarding. They will not be replayed.".into());
        } else {
            lines.push(format!("{} message(s) waiting:", rows.len()));
        }
        for r in rows {
            let id = r["admission_id"].as_str().unwrap_or("");
            let valid = !id.is_empty()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c));
            let preview = clean(r["text"].as_str().unwrap_or(""))
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let preview = if preview.chars().count() > 80 {
                format!("{}…", preview.chars().take(79).collect::<String>())
            } else {
                preview
            };
            lines.push(if preview.is_empty() {
                format!("    ({label} {})", if valid { id } else { "?" })
            } else {
                format!("    \"{preview}\"")
            });
            if valid && interactive && status == "unknown" {
                lines.push(format!("/discard {id}"));
            }
        }
    }
    lines
}

pub fn approval_answer(prompt: &Value, answer: &str) -> Result<Value, String> {
    let (choice, picked) = answer.trim().split_once(' ').unwrap_or((answer.trim(), ""));
    if choice.is_empty() {
        return Err("missing approval choice".into());
    }
    let mut result = json!({"choice":choice});
    if choice == "deny" || prompt["jobs"].is_null() {
        return Ok(result);
    }
    let jobs = prompt["jobs"]
        .as_array()
        .ok_or("invalid job card")?
        .iter()
        .map(|j| j["index"].as_i64().ok_or("invalid job number"))
        .collect::<Result<Vec<_>, _>>()?;
    if jobs.is_empty() {
        return Ok(result);
    }
    let included = if picked.trim().is_empty() {
        jobs.clone()
    } else {
        picked
            .replace(' ', "")
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<i64>().map_err(|_| "invalid job selection"))
            .collect::<Result<Vec<_>, _>>()?
    };
    if included.is_empty() || included.iter().any(|n| !jobs.contains(n)) {
        return Err("job outside card".into());
    }
    result["include"] = json!(included);
    Ok(result)
}

pub struct GatewayChatView {
    pub queue: Queue,
    pub generation: u64,
    pub prompts: BTreeMap<String, Value>,
    pub mutations: PreparedMutations,
    pub finite: bool,
    pub admission: Option<String>,
    pub last_completion: Option<String>,
    pub unsaved: Option<String>,
    pub gap: bool,
    streams: BTreeMap<String, String>,
    cut: BTreeSet<String>,
}

impl GatewayChatView {
    pub fn new(snapshot: &Value, finite: bool) -> Result<Self, String> {
        let sid = snapshot["stored_session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid session")?;
        let mut queue = Queue::new(sid);
        queue.publish(
            snapshot["pending"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            snapshot["info"]["running"] == true,
        );
        let mut prompts = BTreeMap::new();
        for p in snapshot["prompts"].as_array().into_iter().flatten() {
            prompts.insert(
                p["prompt_id"]
                    .as_str()
                    .ok_or("missing prompt id")?
                    .to_owned(),
                p.clone(),
            );
        }
        Ok(Self {
            queue,
            generation: snapshot["execution_generation"].as_u64().unwrap_or(0),
            prompts,
            mutations: PreparedMutations::default(),
            finite,
            admission: None,
            last_completion: None,
            unsaved: None,
            gap: false,
            streams: BTreeMap::new(),
            cut: BTreeSet::new(),
        })
    }

    pub fn submit<T: Transport>(
        &mut self,
        client: &mut GatewayClient<T>,
        text: &str,
    ) -> Result<Value, String> {
        if self.gap
            || !self.prompts.is_empty()
            || self.queue.pending.iter().any(|p| p["status"] == "unknown")
            || (self.finite && self.admission.is_some())
        {
            return Err("session blocked".into());
        }
        let id = client.transport.request_id();
        if id.is_empty() {
            return Err("invalid input id".into());
        }
        let mut p = json!({"input_id":id,"session_id":self.queue.session,"text":text});
        if self.finite {
            p["finite"] = json!(true);
        } else if client.reply_surface_supported {
            p["surface"] = json!("cli");
        }
        self.mutations.retire(&self.queue.session);
        let receipt = client
            .call("prompt.submit", p, None)
            .map_err(|e| e.reason().to_owned())?;
        if receipt["voice_stopped"] != true {
            self.admission = Some(
                receipt["admission_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("admission outcome unknown")?
                    .into(),
            );
        }
        Ok(receipt)
    }

    pub fn dispatch(&mut self, frame: &Value) -> Option<String> {
        let e = &frame["params"];
        if frame["method"] != "event" || e["session_id"].as_str()? != self.queue.session {
            return None;
        }
        let p = &e["payload"];
        let kind = e["type"].as_str()?;
        let id = e["admission_id"]
            .as_str()
            .or_else(|| p["admission_id"].as_str())
            .unwrap_or("");
        if let Some(g) = e["execution_generation"].as_u64() {
            if g < self.generation {
                return None;
            }
            self.generation = g;
        }
        match kind {
            "session.replay_gap" => {
                self.gap = true;
                self.cut.extend(self.streams.keys().cloned());
                self.cut.extend(self.admission.iter().cloned());
            }
            "session.info" => {
                if let Some(rows) = p["pending"].as_array() {
                    self.queue.publish(rows, p["running"] == true);
                }
                self.generation = self
                    .generation
                    .max(p["execution_generation"].as_u64().unwrap_or(0));
            }
            "approval.request" | "clarify.request" => {
                self.prompts
                    .insert(p["prompt_id"].as_str()?.into(), p.clone());
            }
            "approval.settled" | "clarify.settled" => {
                self.prompts.remove(p["prompt_id"].as_str()?);
            }
            _ if self.finite && self.admission.as_deref() != Some(id) => {}
            "message.delta" if !self.gap && !self.cut.contains(id) => {
                let text = ["text", "delta", "content"]
                    .iter()
                    .find_map(|&k| p[k].as_str().filter(|s| !s.is_empty()))?;
                let text = clean(text);
                self.streams.entry(id.into()).or_default().push_str(&text);
                return Some(text);
            }
            "tool.start" => {
                self.streams.remove(id);
                if !self.finite {
                    return Some(clean(p["tool_name"].as_str().unwrap_or("tool")));
                }
            }
            "message.complete" => {
                let shown = self.streams.remove(id).unwrap_or_default();
                let text = clean(
                    p["text"]
                        .as_str()
                        .or_else(|| p["content"].as_str())
                        .unwrap_or(""),
                );
                self.last_completion = Some(id.into());
                if let Some(s) = p["unsaved"].as_str().filter(|s| !s.is_empty()) {
                    self.unsaved = Some(clean(s));
                }
                let mut out = if self.cut.remove(id) {
                    gateway_replay_gap::owed_reply(&shown, &text)
                } else if text.trim() == shown.trim() {
                    String::new()
                } else {
                    text.strip_prefix(&shown)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("\n{text}"))
                };
                if self.unsaved.is_some()
                    || p["status"] == "interrupted"
                    || p["failure_reason"] == "disk_full"
                {
                    if let Some(w) = p["warning"].as_str() {
                        out.push_str(&format!("\n{}", clean(w)));
                    }
                }
                return Some(out);
            }
            "status.update" | "notification.show" if !self.finite => {
                return Some(clean(p["text"].as_str()?))
            }
            _ => {}
        }
        None
    }

    pub fn reattach(&mut self, snapshot: &Value) -> Result<(), String> {
        let next = Self::new(snapshot, self.finite)?;
        if next.queue.session != self.queue.session || next.generation < self.generation {
            return Err("stale session snapshot".into());
        }
        self.generation = next.generation;
        self.queue.publish(&next.queue.pending, next.queue.running);
        self.prompts = next.prompts;
        self.gap = false;
        Ok(())
    }
}

crate::native::inputs::fields! {
    Event {
        params => {},
    }
    Params {
        admission_id,
        payload => {},
        session_id,
        type_field ["type"],
    }
    Payload {
        admission_id,
        content || "",
        delta,
        failure_reason,
        is_error => false,
        model,
        name || "tool",
        result,
        status,
        tool_call_id || null,
        tool_name,
        unsaved,
        warning,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        model,
    }
    Job {
        name,
        summary,
    }
    Result {
        error,
        failed,
        final_response || "",
        interrupt_message,
        interrupted,
        model,
        note,
        session_id,
        status,
        storage_warning,
        summary,
        value,
    }
    Row {
        text,
    }
    Snapshot {
        execution_generation => 0,
        info || {},
        messages,
        pending => [],
        prompts => [],
    }
}

pub const PREVIEW_CHARS: usize = 80;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        outcome,
    }
    Summary {
        headline,
        note,
    }
    Terminal {
        content || "",
        outcome,
        receipt ["_receipt"],
        replay_gap,
        text,
    }
}

crate::native::inputs::required! {
    Job {
        index_field ["index"],
    }
    Lost {
        admission_id,
        execution_generation,
    }
    Payload {
        model,
        prompt_id,
        text,
    }
    Prompt {
        command,
        execution_generation,
        kind,
        prompt_id,
    }
    Receipt {
        admission_id,
    }
    Refusal {
        confirm_message,
    }
    Result {
        lines,
        model,
        storage_warning,
    }
    Row {
        admission_id,
        status,
    }
    Snapshot {
        execution_generation,
        stored_session_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Job {
        summary_or_name ["summary", "name"],
    }
    Payload {
        text_or_content ["text", "content"],
        text_or_delta_or_content ["text", "delta", "content"],
        tool_name_or_name ["tool_name", "name"],
    }
    Prompt {
        description_or_question ["description", "question"],
    }
    Terminal {
        text_or_content ["text", "content"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prompt {
        approval_kind,
        choices => [],
        command,
        description,
        jobs,
        question || "Approval required",
    }
    Recovered {
        result || {},
    }
}

crate::native::inputs::checks! {
    Payload {
        failure_reason_is_disk_full ["failure_reason"] eq => "disk_full",
        has_model ["model"] truthy,
        status_is_interrupted ["status"] eq => "interrupted",
    }
    Prompt {
        has_command ["command"] truthy,
    }
    Result {
        has_failed ["failed"] truthy,
        has_interrupted ["interrupted"] truthy,
        has_storage_warning ["storage_warning"] truthy,
        status_is_cancelled ["status"] eq => "cancelled",
        status_is_noop ["status"] eq => "noop",
        status_is_preview ["status"] eq => "preview",
    }
    Snapshot {
        has_messages ["messages"] truthy,
    }
}

crate::native::inputs::normalized! {
    Payload {
        text_strip ["text"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_view_ignores_other_admissions_and_other_sessions() {
        let mut v = GatewayChatView::new(&json!({"stored_session_id":"s"}), true).unwrap();
        v.admission = Some("a".into());
        let mut frame = json!({"method":"event","params":{"session_id":"s","admission_id":"b","type":"message.delta","payload":{"text":"hi"}}});
        assert_eq!(v.dispatch(&frame), None);
        frame["params"]["admission_id"] = json!("a");
        assert_eq!(v.dispatch(&frame), Some("hi".into()));
        frame["params"]["session_id"] = json!("other");
        assert_eq!(v.dispatch(&frame), None);
    }

    #[test]
    fn restricts_approval_to_displayed_jobs() {
        let p = json!({"jobs":[{"index":2},{"index":5}]});
        assert!(approval_answer(&p, "once 3").is_err());
        assert_eq!(
            approval_answer(&p, "once 5").unwrap()["include"],
            json!([5])
        );
        assert_eq!(
            approval_answer(&p, "deny").unwrap(),
            json!({"choice":"deny"})
        );
    }
}
