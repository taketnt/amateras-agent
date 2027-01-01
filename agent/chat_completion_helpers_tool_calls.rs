//! Reassemble incremental tool calls, including providers reusing index zero.
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
#[derive(Default)]
struct Arguments {
    depth: i64,
    started: bool,
    quoted: bool,
    escaped: bool,
    text: String,
}
impl Arguments {
    fn closed(&self) -> bool {
        self.started && self.depth == 0 && !self.quoted
    }
    fn append(&mut self, s: &str) {
        for b in s.bytes() {
            if self.quoted {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.quoted = false;
                }
            } else {
                match b {
                    b'"' => self.quoted = true,
                    b'{' | b'[' => {
                        self.started = true;
                        self.depth += 1;
                    }
                    b'}' | b']' => self.depth -= 1,
                    _ => {}
                }
            }
        }
        self.text.push_str(s);
    }
}
#[derive(Default)]
pub struct ToolCallAccumulator {
    calls: BTreeMap<usize, Value>,
    notified: HashSet<usize>,
    last: HashMap<usize, Value>,
    active: HashMap<usize, usize>,
    arguments: HashMap<usize, Arguments>,
}
impl ToolCallAccumulator {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn materialize(&mut self) -> &BTreeMap<usize, Value> {
        for (i, args) in &self.arguments {
            if let Some(call) = self.calls.get_mut(i) {
                call["function"]["arguments"] = args.text.clone().into();
            }
        }
        &self.calls
    }
    pub fn feed(&mut self, delta: &Value) -> Option<String> {
        let raw = delta["index"].as_u64().unwrap_or(0) as usize;
        let id = &delta["id"];
        let f = &delta["function"];
        let name = f["name"].as_str().filter(|s| !s.is_empty());
        let mut slot = *self.active.entry(raw).or_insert(raw);
        let has_id =
            id.as_str().is_some_and(|s| !s.is_empty()) || id.is_number() && id.as_i64() != Some(0);
        if has_id
            && self.last.get(&raw).is_some_and(|old| id != old)
            && name.is_some()
            && (self
                .calls
                .get(&slot)
                .and_then(|v| v["function"]["name"].as_str())
                != name
                || self.arguments.get(&slot).is_some_and(Arguments::closed))
        {
            slot = self.calls.last_key_value()?.0.checked_add(1)?;
            self.active.insert(raw, slot);
        }
        if has_id {
            self.last.insert(raw, id.clone());
        }
        let row=self.calls.entry(slot).or_insert_with(||json!({"id":"","type":"function","function":{"name":"","arguments":""},"extra_content":null}));
        if id.is_number() {
            row["id"] = id.to_string().into();
        } else if has_id {
            row["id"] = id.clone();
        }
        if let Some(s) = name {
            row["function"]["name"] = s.into();
        }
        if let Some(s) = f["arguments"].as_str() {
            self.arguments.entry(slot).or_default().append(s);
        }
        if let Some(s) = f["thought_signature"].as_str().filter(|s| !s.is_empty()) {
            row["thought_signature"] = s.into();
        }
        let extra = if delta["extra_content"].is_null() {
            &delta["model_extra"]["extra_content"]
        } else {
            &delta["extra_content"]
        };
        if !extra.is_null() {
            row["extra_content"] = extra.clone();
        }
        let name = row["function"]["name"].as_str()?;
        (!name.is_empty() && self.notified.insert(slot)).then(|| name.to_owned())
    }
}

crate::native::inputs::required! {
    Entry {
        function,
    }
}

crate::native::inputs::assign! {
    Entry {
        set_extra_content ["extra_content"],
        set_id ["id"],
    }
}
