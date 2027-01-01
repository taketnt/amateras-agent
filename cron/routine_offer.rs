//! Optional routine proposal construction. Never initiate inference or create a
//! schedule here. Only a reviewed response may be submitted for confirmation.
use super::{jobs_normalize::truthy, suggestions::SuggestionStore};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, VecDeque},
    io,
};

pub const TASK: &str = "routine_offer";
pub const TIMEOUT_SECONDS: u64 = 8;
pub const MAX_ASKS: usize = 3;
const MAX_LISTED: usize = 20;
const MAX_STATES: usize = 1000;
const BOOKKEEPING: &[&str] = &[
    "clarify",
    "cronjob",
    "delegation",
    "desktop_ui",
    "kanban",
    "memory",
    "onboarding",
    "project",
    "skills",
    "todo",
    "tts",
];
pub const PROMPT: &str = r#"Is this completed task useful to repeat because its sources keep changing?
Reply NONE for a one-off result, a declined or duplicate offer, a request against scheduling, or uncertainty.
Otherwise return a JSON object with name, schedule and prompt. Choose the least frequent useful schedule during waking hours. In the user's language, write a short name and a self-contained prompt of up to 60 words. Preserve the sources and format. Only read and report. Never send, buy, edit or delete. Use [SILENT] only for checks awaiting a change."#;

pub fn task_key(request: &str) -> String {
    let normalized = request.to_lowercase().replace('ß', "ss").replace('ς', "σ");
    let words = normalized
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let hash = format!("{:x}", Sha256::digest(words.as_bytes()));
    format!("{TASK}:{}", &hash[..16])
}

#[derive(Debug, Default)]
pub struct SessionState {
    pub asked: usize,
    pub offered: bool,
}
#[derive(Default)]
pub struct OfferStates {
    entries: VecDeque<(String, SessionState)>,
}
impl OfferStates {
    pub fn session(&mut self, id: &str) -> &mut SessionState {
        if let Some(i) = self.entries.iter().position(|(key, _)| key == id) {
            return &mut self.entries[i].1;
        }
        if self.entries.len() >= MAX_STATES {
            self.entries.pop_front();
        }
        self.entries.push_back((id.into(), SessionState::default()));
        &mut self.entries.back_mut().unwrap().1
    }
}

pub fn routine_offer_enabled(group: Option<&str>) -> bool {
    group == Some("on")
}
pub fn text(content: &Value) -> String {
    match content {
        Value::Array(parts) => parts
            .iter()
            .filter(|part| part["type"] == "text")
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .into(),
        _ => content.as_str().unwrap_or("").trim().into(),
    }
}

#[derive(Default)]
pub struct TurnEligibility {
    pub enabled: bool,
    pub platform: String,
    pub request: String,
    pub unattended: bool,
    pub finite: bool,
    pub side_agent: bool,
    pub moved_on: bool,
    pub has_cron_guidance: bool,
    pub can_request_consent: bool,
    pub local_server: bool,
}
pub fn qualifies(turn: &TurnEligibility, result: &Value) -> bool {
    turn.enabled
        && turn.can_request_consent
        && turn.has_cron_guidance
        && matches!(turn.platform.as_str(), "cli" | "tui" | "desktop")
        && !turn.request.trim().is_empty()
        && !turn.unattended
        && !turn.finite
        && !turn.side_agent
        && !turn.local_server
        && !turn.moved_on
        && result["completed"] == true
        && !truthy(&result["interrupted"])
        && !truthy(&result["failed"])
        && text(&result["pending_steer"]).is_empty()
        && !text(&result["final_response"]).is_empty()
}

/// The caller supplies the reanchored messages, compound-call expander and
/// sandbox allowlist. Source text is inspected without evaluating any code.
pub fn called_tools(
    messages: &[Value],
    expand: impl Fn(&Value) -> Vec<(String, Value)>,
    sandbox: &BTreeSet<String>,
) -> Vec<String> {
    let mut names = Vec::new();
    for call in messages
        .iter()
        .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
    {
        let func = &call["function"];
        let name = func["name"].as_str().unwrap_or_default();
        let args: Value = func["arguments"]
            .as_str()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| json!({}));
        let entries = if name == "tool_call" {
            expand(&args)
        } else {
            vec![(name.into(), args)]
        };
        for (name, args) in entries {
            let code = name == "execute_code";
            names.push(name);
            if code {
                let body = args["code"].as_str().unwrap_or_default();
                for (idx, _) in body.match_indices('(') {
                    let token = body[..idx]
                        .trim_end()
                        .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or_default();
                    if sandbox.contains(token) {
                        names.push(token.into())
                    }
                }
            }
        }
    }
    names
}
pub fn toolsets(names: &[String], lookup: impl Fn(&str) -> Option<String>) -> BTreeSet<String> {
    names
        .iter()
        .filter_map(|n| {
            lookup(n)
                .map(|s| s.strip_prefix("mcp-").unwrap_or(&s).to_owned())
                .or_else(|| n.starts_with("connectors__").then(|| "connections".into()))
        })
        .collect()
}

pub fn job_toolsets(
    used: &BTreeSet<String>,
    read_only: &BTreeSet<String>,
    builtin: &BTreeSet<String>,
    no_mcp: &str,
) -> Option<Vec<String>> {
    let mut needed = used
        .iter()
        .filter(|s| !BOOKKEEPING.contains(&s.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>();
    if needed.is_subset(read_only) {
        return None;
    }
    let only_builtin = needed
        .iter()
        .all(|s| s == "connections" || builtin.contains(s));
    needed.insert("web".into());
    let mut tools: Vec<_> = needed.into_iter().collect();
    if only_builtin {
        tools.push(no_mcp.into())
    }
    Some(tools)
}

fn listed(lines: impl Iterator<Item = String>) -> String {
    let mut rows = VecDeque::new();
    for line in lines {
        if rows.len() == MAX_LISTED {
            rows.pop_front();
        }
        rows.push_back(line);
    }
    if rows.is_empty() {
        "none".into()
    } else {
        rows.into_iter().collect::<Vec<_>>().join("; ")
    }
}
pub struct OfferQuestion {
    pub key: String,
    pub prompt: String,
}
pub fn offer(
    state: &mut SessionState,
    turn: &TurnEligibility,
    result: &Value,
    names: &[String],
    used: &BTreeSet<String>,
    records: &[Value],
    jobs: &[Value],
) -> Option<OfferQuestion> {
    if !qualifies(turn, result) || state.offered || state.asked >= MAX_ASKS {
        return None;
    }
    if names
        .iter()
        .any(|n| matches!(n.as_str(), "cronjob_manage" | "delegate_task"))
        || used.iter().all(|s| BOOKKEEPING.contains(&s.as_str()))
    {
        return None;
    }
    let key = task_key(&turn.request);
    if records.iter().any(|v| v["dedup_key"] == key) {
        return None;
    }
    let declined = listed(
        records
            .iter()
            .filter(|v| {
                v["status"] == "dismissed"
                    && v["dedup_key"]
                        .as_str()
                        .is_some_and(|k| k.starts_with("routine_offer:"))
            })
            .map(|v| v["title"].as_str().unwrap_or_default().to_owned()),
    );
    let kept = listed(jobs.iter().map(|j| {
        format!(
            "{} ({})",
            j["name"].as_str().unwrap_or_default(),
            j["schedule_display"].as_str().unwrap_or_default()
        )
    }));
    state.asked += 1;
    Some(OfferQuestion {
        key,
        prompt: format!("{PROMPT}\nExisting jobs: {kept}\nDeclined offers: {declined}"),
    })
}

pub fn parse(answer: &str) -> Option<Value> {
    let s = answer.get(answer.find('{')?..=answer.rfind('}')?)?;
    let raw: Value = serde_json::from_str(s).ok()?;
    let mut spec = json!({});
    for name in ["name", "schedule", "prompt"] {
        let val = raw[name].as_str()?.trim();
        if val.is_empty() {
            return None;
        }
        spec[name] = val.into();
    }
    Some(spec)
}
pub fn proposal(
    answer: &str,
    moved_on: bool,
    enabled_toolsets: Option<Vec<String>>,
) -> Option<Value> {
    if moved_on {
        return None;
    }
    let mut spec = parse(answer)?;
    spec["action"] = "create".into();
    spec["enabled_toolsets"] = json!(enabled_toolsets);
    if spec["prompt"].as_str()?.contains("[SILENT]") {
        spec["continuity"] = true.into()
    }
    Some(spec)
}
pub fn remember(store: &SuggestionStore, key: &str, job: &Value, accepted: bool) -> io::Result<()> {
    let description = job["prompt"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect::<String>();
    store.record_answer(
        job["name"].as_str().unwrap_or_default(),
        &description,
        "usage",
        key,
        accepted,
    )
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct State {
        asked: i64 => 0,
        offered: bool => false,
    }
}

crate::native::inputs::fields! {
    Message {
        tool_calls,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Call {
        function || {},
    }
    Function {
        arguments,
        name,
    }
    Job {
        prompt || "",
        schedule_display,
    }
    Reply {
        error || "",
        proposed,
    }
    Result {
        completed,
        failed,
        final_response,
        interrupted,
        messages || [],
        pending_steer,
    }
}

crate::native::inputs::required! {
    Entry {
        arguments,
        name,
    }
    Spec {
        prompt,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        interrupted_or_failed ["interrupted", "failed"],
    }
}

crate::native::inputs::assign! {
    Args {
        set_continuity ["continuity"] => true,
    }
}

crate::native::inputs::checks! {
    Function {
        name_is_tool_call ["name"] eq => "tool_call",
    }
    Reply {
        has_proposed ["proposed"] truthy,
    }
    Result {
        completed_is_true ["completed"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reviewed_specs_are_projected() {
        assert_eq!(task_key("Straße!  News"), task_key("STRASSE NEWS"));
        let answer =
            r#"{"name":" Test ","schedule":"daily","prompt":"check [SILENT]","script":"never.sh"}"#;
        let spec = proposal(answer, false, None).unwrap();
        assert!(spec.get("script").is_none());
        assert_eq!(spec["continuity"], true);
        assert!(proposal(answer, true, None).is_none());
        assert!(proposal("NONE", false, None).is_none());
    }
    #[test]
    fn disabled_by_default() {
        assert!(!routine_offer_enabled(None));
        let turn = TurnEligibility::default();
        assert!(!qualifies(
            &turn,
            &json!({"completed":true,"final_response":"ok"})
        ));
    }
}
