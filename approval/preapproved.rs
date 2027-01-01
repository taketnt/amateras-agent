//! Track actions skipped in a preapproved-only session.
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};
const MAX_ITEMS: usize = 50;
const MAX_EXPORT: usize = 4096;
#[derive(Debug, Default, Clone)]
pub struct Skipped {
    pub items: Vec<Value>,
    pub total: u64,
}
static ACTIVE: LazyLock<Mutex<HashMap<String, Skipped>>> = LazyLock::new(Default::default);
fn sessions() -> MutexGuard<'static, HashMap<String, Skipped>> {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn safe_target(target: &str) -> String {
    let lower = target.to_ascii_lowercase();
    if target.contains(['@', '?', '='])
        || [
            "token",
            "secret",
            "password",
            "passwd",
            "api_key",
            "api-key",
            "authorization",
            "bearer",
            "credential",
            "cookie",
            "sk-",
            "ghp_",
            "github_pat_",
            "xox",
            "akia",
            "eyj",
        ]
        .iter()
        .any(|s| lower.contains(*s))
    {
        return "[redacted]".into();
    }
    target
        .split_whitespace()
        .take(200)
        .map(|s| if s.len() > 48 { "[redacted]" } else { s })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}
fn entry(kind: &str, target: &str) -> Value {
    let kind: String = kind.chars().filter(|c| !c.is_control()).take(40).collect();
    json!({"kind":kind,"target":safe_target(target),"at":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()})
}
impl Skipped {
    fn append(&mut self, items: Vec<Value>, count: u64) {
        self.total = self.total.saturating_add(count.max(items.len() as u64));
        self.items.extend(items);
        self.items
            .drain(..self.items.len().saturating_sub(MAX_ITEMS));
    }
}
pub fn enable(session: &str) -> bool {
    let mut state = sessions();
    if session.trim().is_empty() || state.contains_key(session) {
        return false;
    }
    state.insert(session.into(), Skipped::default());
    true
}
pub fn disable(session: &str) -> Skipped {
    sessions().remove(session).unwrap_or_default()
}
pub fn is_active(session: &str) -> bool {
    sessions().contains_key(session)
}
pub fn held(session: &str) -> Option<Skipped> {
    sessions().get(session).cloned()
}
pub fn skipped(session: &str) -> Skipped {
    held(session).unwrap_or_default()
}
pub fn refusal_text(kind: &str, target: &str) -> String {
    format!("Blocked {kind} ({}). This session permits preapproved actions only. Do not retry. Report the skipped action.",safe_target(target))
}
pub fn refuse(session: &str, kind: &str, target: &str) -> Option<String> {
    sessions()
        .get_mut(session)?
        .append(vec![entry(kind, target)], 1);
    Some(refusal_text(kind, target))
}
pub fn transfer(old: &str, new: &str) {
    if new.trim().is_empty() || old == new {
        return;
    }
    let mut state = sessions();
    if let Some(prev) = state.remove(old) {
        state
            .entry(new.into())
            .or_default()
            .append(prev.items, prev.total);
    }
}
pub fn resume(session: &str, report: Option<Skipped>) {
    if session.trim().is_empty() {
        return;
    }
    if let Some(r) = report {
        let mut next = Skipped::default();
        next.append(r.items, r.total);
        sessions().insert(session.into(), next);
    }
}
pub fn export(session: &str) -> Option<String> {
    let r = held(session)?;
    let mut items: Vec<Value> = r
        .items
        .iter()
        .map(|v| json!({"kind":v["kind"],"target":v["target"]}))
        .collect();
    loop {
        let raw = json!({"items":items,"total":r.total}).to_string();
        if raw.len() <= MAX_EXPORT || items.is_empty() {
            return Some(raw);
        }
        items.remove(0);
    }
}
pub fn absorb(session: &str, raw: &str) {
    if raw.len() > MAX_EXPORT * 4 {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let (Some(items), Some(total)) = (v["items"].as_array(), v["total"].as_u64()) else {
        return;
    };
    let entries = items
        .iter()
        .skip(items.len().saturating_sub(MAX_ITEMS))
        .filter_map(|i| Some(entry(i["kind"].as_str()?, i["target"].as_str()?)))
        .collect();
    if let Some(report) = sessions().get_mut(session) {
        report.append(entries, total);
    }
}
pub fn format_skipped(report: &Skipped) -> String {
    if report.total == 0 {
        return "Skipped while preapproved-only: none.".into();
    }
    let mut out = format!("Skipped while preapproved-only ({}):", report.total);
    for item in &report.items {
        let kind = item["kind"].as_str().unwrap_or_default();
        let target = item["target"].as_str().unwrap_or_default();
        out.push_str(&format!("\n  - {kind}: {target}"));
    }
    let hidden = report.total.saturating_sub(report.items.len() as u64);
    if hidden > 0 {
        out.push_str(&format!("\n  ... and {hidden} earlier item(s)."))
    }
    out
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Skipped {
        items => [],
        total => 0,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        items,
        total,
    }
}

pub const SKIPPED_MAX: usize = 50;
pub const TARGET_MAX: usize = 200;
pub const KIND_MAX: usize = 40;
pub const EXPORT_MAX: usize = 4096;

crate::native::inputs::required! {
    Data {
        items,
        total,
    }
    Item {
        kind,
        target,
    }
}
