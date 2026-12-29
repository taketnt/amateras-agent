//! A batch retains question order and never publishes internal question metadata.
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
pub struct Batch {
    pub(crate) questions: Vec<Value>,
    pub(crate) ids: Vec<String>,
}
impl Batch {
    pub fn new(questions: &[Value]) -> Result<Self, &'static str> {
        let mut ids = Vec::new();
        let mut wire = Vec::new();
        let mut seen = BTreeSet::new();
        for q in questions {
            let id = q["qid"]
                .as_str()
                .filter(|s| !s.is_empty() && seen.insert(*s))
                .ok_or("invalid_params")?;
            ids.push(id.into());
            let mut item = json!({});
            for k in ["qid", "question", "choices", "multi_select"] {
                if !q[k].is_null() {
                    item[k] = q[k].clone()
                }
            }
            wire.push(item)
        }
        if ids.is_empty() {
            return Err("invalid_params");
        }
        Ok(Self {
            questions: wire,
            ids,
        })
    }
    pub fn settle(&self, result: &Value) -> Value {
        let mut clean = Map::new();
        let Some(answers) = result["answers"].as_object() else {
            return json!({"answers":{},"outcome":"cancelled"});
        };
        for id in &self.ids {
            if let Some(v) = answers.get(id) {
                clean.insert(id.clone(), json!(v.as_str()));
            }
        }
        let outcome = match result["outcome"].as_str() {
            Some(s @ ("submitted" | "timed_out" | "cancelled")) => s,
            _ => "cancelled",
        };
        json!({"answers":clean,"outcome":outcome})
    }
}
pub fn ask_clarify_batch(
    questions: &[Value],
    live: bool,
    ask: impl FnOnce(&Batch) -> Option<Value>,
    interrupted: impl FnOnce() -> bool,
) -> Value {
    let cancelled = json!({"answers":{},"outcome":"cancelled"});
    if !live {
        return cancelled;
    }
    let Ok(batch) = Batch::new(questions) else {
        return cancelled;
    };
    match ask(&batch) {
        Some(v) => batch.settle(&v),
        None if interrupted() => cancelled,
        None => json!({"answers":{},"outcome":"timed_out"}),
    }
}
