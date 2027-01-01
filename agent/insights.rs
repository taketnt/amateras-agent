//! Counts from persisted assistant calls and tool results. Reconcile the two
//! representations within one session before adding across sessions.
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
struct Skill {
    views: u64,
    edits: u64,
    last: Option<f64>,
}
#[derive(Default)]
pub struct UsageBreakdown {
    current: Option<String>,
    counts: BTreeMap<String, (u64, u64)>,
    totals: BTreeMap<String, u64>,
    skills: BTreeMap<String, Skill>,
}
fn decode(v: &Value) -> Option<Value> {
    match v {
        Value::String(raw) => serde_json::from_str(raw).ok(),
        Value::Array(_) | Value::Object(_) => Some(v.clone()),
        _ => None,
    }
}
fn label(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}
fn percentage(n: u64, total: u64) -> f64 {
    if total == 0 {
        0.
    } else {
        100. * n as f64 / total as f64
    }
}
impl UsageBreakdown {
    fn flush(&mut self) {
        for (name, (calls, results)) in std::mem::take(&mut self.counts) {
            *self.totals.entry(name).or_default() += calls.max(results);
        }
    }
    /// Feed messages ordered by session ID. No message text or argument
    /// payload is retained in the report.
    pub fn push(&mut self, session: &str, row: &Value) {
        if self.current.as_deref() != Some(session) {
            self.flush();
            self.current = Some(session.to_owned());
        }
        match row["role"].as_str() {
            Some("tool") => {
                if let Some(name) = label(&row["tool_name"]).or_else(|| label(&row["name"])) {
                    self.counts.entry(name.into()).or_default().1 += 1;
                }
            }
            Some("assistant") => {
                let Some(Value::Array(calls)) = decode(&row["tool_calls"]) else {
                    return;
                };
                for call in calls {
                    let function = &call["function"];
                    let Some(name) = label(&function["name"]) else {
                        continue;
                    };
                    self.counts.entry(name.into()).or_default().0 += 1;
                    if !matches!(name, "skill_view" | "skill_manage") {
                        continue;
                    }
                    let Some(args) = decode(&function["arguments"]) else {
                        continue;
                    };
                    let Some(skill) = label(&args["name"]) else {
                        continue;
                    };
                    let entry = self.skills.entry(skill.into()).or_default();
                    if name == "skill_view" {
                        entry.views += 1
                    } else {
                        entry.edits += 1
                    }
                    if let Some(timestamp) = row["timestamp"].as_f64() {
                        entry.last = Some(entry.last.map_or(timestamp, |t| t.max(timestamp)))
                    }
                }
            }
            _ => {}
        }
    }
    pub fn finish(mut self) -> Value {
        self.flush();
        let total = self.totals.values().sum();
        let mut tools: Vec<_> = self.totals.into_iter().collect();
        tools.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let tools:Vec<_>=tools.into_iter().map(|(name,count)|json!({"tool":name,"count":count,"percentage":percentage(count,total)})).collect();
        let views: u64 = self.skills.values().map(|s| s.views).sum();
        let edits: u64 = self.skills.values().map(|s| s.edits).sum();
        let actions = views + edits;
        let mut skills: Vec<_> = self.skills.into_iter().collect();
        skills.sort_by(|(a, x), (b, y)| {
            (y.views + y.edits, y.views, y.edits)
                .cmp(&(x.views + x.edits, x.views, x.edits))
                .then_with(|| {
                    y.last
                        .unwrap_or_default()
                        .total_cmp(&x.last.unwrap_or_default())
                })
                .then_with(|| b.cmp(a))
        });
        let top:Vec<_>=skills.into_iter().map(|(name,s)|json!({
            "skill":name,"view_count":s.views,"manage_count":s.edits,"total_count":s.views+s.edits,
            "last_used_at":s.last,"percentage":percentage(s.views+s.edits,actions)
        })).collect();
        json!({"tools":tools,"skills":{"summary":{"total_skill_loads":views,"total_skill_edits":edits,
             "total_skill_actions":actions,"distinct_skills_used":top.len()},"top_skills":top}})
    }
}
