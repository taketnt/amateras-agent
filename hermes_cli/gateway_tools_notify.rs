//! Queued turns and viewer frames are scoped to one gateway session.
use super::gateway_agent::{review_summary_line, rpc, Authorized};
use crate::gateway::session_client::client_kind;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub fn card(params: &Value) -> Option<&Value> {
    let p = &params["payload"];
    if p["display_kind"].as_str()?.is_empty()
        || p["display_text"].as_str()?.trim().is_empty()
        || p["text"].as_str()?.is_empty()
    {
        return None;
    }
    Some(p)
}

pub fn viewer_turn_label(client: &Value) -> String {
    let surface = match client_kind(client) {
        Some("desktop") => "Desktop",
        Some("tui") => "TUI",
        Some("webapp") => "Webapp",
        Some("mobile") => "Mobile",
        _ => client["name"].as_str().unwrap_or_default(),
    };
    if surface.is_empty() {
        "Continued elsewhere".into()
    } else {
        format!("Continued on {surface}")
    }
}

#[derive(Default)]
struct Viewer {
    client: Value,
    labeled: bool,
    tools: BTreeMap<String, f64>,
    shown: BTreeSet<String>,
    last_tool: Option<String>,
}

#[derive(Default)]
pub struct Notifications {
    session: String,
    queued: VecDeque<(String, String)>,
    missed: BTreeSet<String>,
    adopted: Option<Value>,
    armed: Option<String>,
    admitted: Option<Value>,
    recovered_seq: Option<u64>,
    viewers: BTreeMap<String, Viewer>,
    pub own_inputs: BTreeSet<String>,
    pub admission_rows: BTreeMap<String, Value>,
    pub pending: VecDeque<Value>,
}

impl Notifications {
    pub fn new(session: &str) -> Self {
        Self {
            session: session.into(),
            ..Self::default()
        }
    }

    pub fn queue(&mut self, id: &str, text: &str) {
        if !id.is_empty() && !self.queued.iter().any(|(k, _)| k == id) {
            self.queued.push_back((id.into(), text.into()));
            self.recovered_seq = None;
        }
    }

    pub fn missed_start(&mut self, p: &Value) {
        if p["session_id"] == self.session && p["type"] == "message.start" {
            if let Some(id) = p["admission_id"]
                .as_str()
                .filter(|id| self.queued.iter().any(|(k, _)| k == id))
            {
                self.missed.insert(id.into());
            }
        }
    }

    fn adopt(&mut self, id: &str, text: &str, receipt: &Value, recovered: bool) {
        self.missed.remove(id);
        let mut a =
            json!({"admission_id":id,"execution_generation":receipt["execution_generation"]});
        if recovered {
            a["recovered"] = json!(true);
        }
        if receipt["status"] == "terminal" {
            a["receipt"] = receipt.clone();
        }
        self.adopted = Some(a);
        self.pending
            .push_front(json!({"admission_id":id,"text":text}));
    }

    pub fn arm_adopted(&mut self, item: &Value) {
        if let Some(a) = &self.adopted {
            if a["admission_id"] == item["admission_id"] {
                self.armed = item["admission_id"].as_str().map(str::to_owned);
            }
        }
    }

    pub fn take_admitted_turn(&mut self, text: &str) -> Option<Value> {
        if let Some(id) = self.armed.take() {
            self.queued.retain(|(k, _)| k != &id);
            self.recovered_seq = None;
            return self.adopted.take();
        }
        self.admitted.take().filter(|v| v["text"] == text)
    }

    pub fn recover_queued(&mut self, c: &mut impl Authorized, seq: u64, pending: &[Value]) {
        if self.adopted.is_some()
            || self.admitted.is_some()
            || (self.recovered_seq == Some(seq) && self.missed.is_empty())
        {
            return;
        }
        self.recovered_seq = Some(seq);
        for (id, text) in self.queued.clone() {
            if !self.missed.contains(&id)
                && pending
                    .iter()
                    .any(|v| v["admission_id"] == id && v["status"] == "queued")
            {
                continue;
            }
            let Ok(r) = rpc(
                c,
                "prompt.receipt",
                json!({"session_id":self.session,"admission_id":id,"include_result":true}),
            ) else {
                self.recovered_seq = None;
                continue;
            };
            if r["admission_id"].as_str().is_some_and(|a| a != id)
                || r["session_id"].as_str().is_some_and(|s| s != self.session)
            {
                self.recovered_seq = None;
                continue;
            }
            match r["status"].as_str() {
                Some("queued") => {
                    self.missed.remove(&id);
                }
                Some("terminal")
                    if matches!(r["outcome"].as_str(), Some("cancelled" | "rejected")) =>
                {
                    self.queued.retain(|(k, _)| k != &id);
                    self.missed.remove(&id);
                }
                Some("started" | "terminal") => {
                    self.adopt(&id, &text, &r, true);
                    return;
                }
                _ => {}
            }
        }
    }

    pub fn queue_admitted_turn(&mut self, frames: &mut VecDeque<Value>, now: f64) -> Vec<Value> {
        let mut out = vec![];
        if let Some(a) = &self.adopted {
            if self.armed.is_some()
                || self
                    .pending
                    .iter()
                    .any(|p| p["admission_id"] == a["admission_id"])
            {
                return out;
            }
            self.adopted = None;
            self.recovered_seq = None;
        }
        if self.admitted.is_some() {
            return out;
        }
        while let Some(f) = frames.pop_front() {
            let p = &f["params"];
            if p["session_id"] != self.session {
                continue;
            }
            if matches!(p["type"].as_str(), Some("review.summary" | "plugin.card")) {
                if let Some(line) = review_summary_line(&p["payload"]) {
                    out.push(json!(line));
                }
                continue;
            }
            if let Some(event) = self.viewer_turn_event(p, false, now) {
                out.push(event);
                continue;
            }
            if p["type"] != "message.start" {
                continue;
            }
            let Some(id) = p["admission_id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            if let Some((_, text)) = self.queued.iter().find(|(k, _)| k == id).cloned() {
                self.adopt(id, &text, p, false);
                break;
            }
            if let Some(v) = card(p) {
                self.admitted = Some(
                    json!({"admission_id":id,"text":v["text"],"execution_generation":p["execution_generation"]}),
                );
                self.pending.push_front(json!({"text":v["text"],"display_kind":v["display_kind"],"display_text":v["display_text"],
                    "notification_category":v["notification_category"].as_str().unwrap_or("result")}));
                break;
            }
        }
        out
    }

    pub fn viewer_turn_event(&mut self, p: &Value, behind: bool, now: f64) -> Option<Value> {
        if p["session_id"] != self.session {
            return None;
        }
        let id = p["admission_id"].as_str().filter(|id| !id.is_empty())?;
        let ty = p["type"].as_str()?;
        let payload = &p["payload"];
        if ty == "message.start" {
            let row = self.admission_rows.get(id)?;
            if row["automation"] == true
                || row["input_id"]
                    .as_str()
                    .is_some_and(|s| self.own_inputs.contains(s))
                || self.queued.iter().any(|(k, _)| k == id)
                || card(p).is_some()
            {
                return None;
            }
            self.viewers.insert(
                id.into(),
                Viewer {
                    client: row["client"].clone(),
                    labeled: behind,
                    ..Viewer::default()
                },
            );
            let text = if row["display_kind"] == "hidden" {
                ""
            } else {
                row["text"].as_str().unwrap_or_default()
            };
            return Some(json!({"kind":"start","client":row["client"],"text":text}));
        }
        let v = self.viewers.get_mut(id)?;
        let relabel = behind && !v.labeled;
        let key = payload["tool_id"].as_str().unwrap_or_default();
        match ty {
            "tool.start" => {
                v.tools.insert(key.into(), now);
                None
            }
            "tool.complete" if payload.is_object() => {
                let mut tool = payload.clone();
                let start = v.tools.remove(key).unwrap_or(now);
                if tool["duration_s"].is_null() {
                    tool["duration_s"] = json!((now - start).max(0.));
                }
                tool["repeat"] = json!(tool["name"].as_str() == v.last_tool.as_deref());
                v.last_tool = tool["name"].as_str().map(str::to_owned);
                v.labeled |= behind;
                Some(json!({"kind":"tool","client":v.client,"tool":tool,"relabel":relabel}))
            }
            "message.interim" | "message.complete" => {
                let text = payload["text"].as_str().unwrap_or_default();
                let fresh = !text.trim().is_empty() && v.shown.insert(text.trim().into());
                if fresh {
                    v.labeled |= behind;
                }
                let result = fresh.then(
                    || json!({"kind":"reply","client":v.client,"text":text,"relabel":relabel}),
                );
                if ty == "message.complete" {
                    self.viewers.remove(id);
                }
                result
            }
            _ => None,
        }
    }
}

crate::native::inputs::fields! {
    Params {
        admission_id,
        execution_generation,
        payload,
        session_id,
        type_field ["type"],
    }
    Payload {
        display_kind,
        display_text,
        duration_s,
        name,
        tool_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        admission_id,
        automation,
        client,
        display_kind,
        input_id,
        status,
        text || "",
    }
    Tool {
        args,
        is_error,
        name || "tool",
        repeat,
        result,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        params,
    }
    Receipt {
        execution_generation,
        outcome,
        status,
    }
}

crate::native::inputs::required! {
    Adopted {
        admission_id,
    }
    Card {
        display_kind,
        display_text,
        text,
    }
    Params {
        admission_id,
    }
    Tool {
        duration_s,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        automation_or_input_id ["automation", "input_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Adopted {
        text,
    }
    Card {
        notification_category || "result",
    }
    Client {
        kind,
        name,
    }
}

crate::native::inputs::assign! {
    Adopted {
        set_receipt ["receipt"],
    }
}

crate::native::inputs::checks! {
    Params {
        has_admission_id ["admission_id"] truthy,
        type_is_message_start ["type"] eq => "message.start",
        type_is_not_message_start ["type"] ne => "message.start",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_id_not_text_controls_replay() {
        let mut n = Notifications::new("s");
        n.queue("a", "identical");
        let mut frames = VecDeque::from([
            json!({"params":{"session_id":"s","admission_id":"a","type":"message.start"}}),
        ]);
        n.queue_admitted_turn(&mut frames, 0.);
        assert!(n.take_admitted_turn("identical").is_none());
        let item = n.pending.pop_front().unwrap();
        n.arm_adopted(&item);
        assert_eq!(
            n.take_admitted_turn("identical").unwrap()["admission_id"],
            "a"
        );
        assert!(n.take_admitted_turn("identical").is_none());
    }
}
