use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
const STATES: [&str; 4] = ["pending", "in_progress", "completed", "cancelled"];
#[derive(Default)]
pub struct TodoStore {
    items: Vec<Value>,
    revision: u64,
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
fn content(s: &str) -> String {
    const MARK: &str = "… [truncated]";
    if s.chars().count() > 4000 {
        s.chars()
            .take(4000 - MARK.chars().count())
            .collect::<String>()
            + MARK
    } else {
        s.into()
    }
}
fn settle(items: &mut Vec<Value>) -> usize {
    if !items.iter().any(|t| t["parent"].is_string()) {
        if let (Some(p), Some(a)) = (
            items.iter().position(|t| t["status"] == "pending"),
            items.iter().position(|t| t["status"] == "in_progress"),
        ) {
            if p < a {
                let active = items.remove(a);
                items.insert(p, active)
            }
        }
    }
    let omitted = items.len().saturating_sub(256);
    items.truncate(256);
    let index: HashMap<String, usize> = items
        .iter()
        .enumerate()
        .map(|(i, t)| (field(t, "id").into(), i))
        .collect();
    for start in 0..items.len() {
        let mut current = start;
        let mut seen = HashSet::new();
        while let Some(parent) = items[current]["parent"].as_str() {
            seen.insert(current);
            let cut = match index.get(parent) {
                None => current,
                Some(&i) if seen.contains(&i) => i,
                Some(&i) => {
                    current = i;
                    continue;
                }
            };
            items[cut].as_object_mut().unwrap().remove("parent");
            break;
        }
    }
    omitted
}
#[cfg(feature = "extended")]
#[path = "todo_tool.patch.rs"]
mod patch;

#[cfg(feature = "extended")]
use patch::prepare;
#[cfg(not(feature = "extended"))]
use prepare_original as prepare;

fn prepare_original(input: &[Value], merge: bool) -> Result<Vec<&Value>, &'static str> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for item in input.iter().rev() {
        if !item.is_object() {
            if merge {
                return Err("expected todo object");
            }
            // Invalid entries each keep their own position on replacement.
            unique.push(item);
            continue;
        }
        let id = field(item, "id");
        if id.is_empty() && merge {
            continue;
        }
        if seen.insert(if id.is_empty() { "?" } else { id }) {
            unique.push(item);
        }
    }
    unique.reverse();
    Ok(unique)
}

impl TodoStore {
    pub fn call(&mut self, args: &Value) -> Result<Value, &'static str> {
        if !args.is_object() {
            return Err("expected object");
        }
        let mut omitted = 0;
        if !args["todos"].is_null() {
            let input = args["todos"].as_array().ok_or("expected todos array")?;
            let merge = args["merge"].as_bool().unwrap_or(false);
            let mut next = if merge { self.items.clone() } else { vec![] };
            let unique = prepare(input, merge)?;
            let mut positions: HashMap<String, usize> = next
                .iter()
                .enumerate()
                .map(|(i, t)| (field(t, "id").into(), i))
                .collect();
            for t in unique {
                if !t.is_object() {
                    next.push(json!({"id":"?", "content":"(invalid item)", "status":"pending"}));
                    continue;
                }
                let id = field(t, "id");
                let id = if id.is_empty() { "?" } else { id };
                let idx = *positions.entry(id.to_string()).or_insert_with(|| {
                    next.push(json!({"id":id,"status":"pending"}));
                    next.len() - 1
                });
                let row = &mut next[idx];
                let text = field(t, "content");
                if !text.is_empty() {
                    row["content"] = json!(content(text))
                } else if row["content"].is_null() {
                    return Err("empty todo content");
                }
                let status = field(t, "status").to_lowercase();
                if STATES.contains(&status.as_str()) {
                    row["status"] = json!(status)
                }
                if t.get("parent").is_some() {
                    let p = field(t, "parent");
                    if p.is_empty() || p == id {
                        row.as_object_mut().unwrap().remove("parent");
                    } else {
                        row["parent"] = json!(p)
                    }
                }
            }
            omitted = settle(&mut next);
            if next != self.items {
                self.items = next;
                self.revision += 1
            }
        }
        let mut summary = json!({"total":self.items.len()});
        for status in STATES {
            summary[status] = json!(self.items.iter().filter(|t| t["status"] == status).count())
        }
        let mut result = json!({"todos":self.items,"revision":self.revision,"summary":summary});
        if omitted > 0 {
            result["not_saved"] =
                json!({"count":omitted,"note":"Only the first 256 tasks were saved."})
        }
        Ok(result)
    }
}

pub fn schema() -> Value {
    json!({"type":"function","function":{
        "name":"todo_list","description":"Read, replace, or merge the session task list by id.",
        "parameters":{"type":"object","properties":{"merge":{"type":"boolean"},"todos":{"type":"array","items":{"type":"object","properties":{
            "id":{"type":"string"},"content":{"type":"string"},"parent":{"type":"string"},"status":{"enum":["pending","in_progress","completed","cancelled"]}
        }}}}}
    }})
}

impl TodoStore {
    pub fn snapshot(&self) -> Value {
        json!({"todos":self.items,"revision":self.revision})
    }
    pub fn restore(snapshot: &Value) -> Result<Self, &'static str> {
        let revision = snapshot["revision"]
            .as_u64()
            .filter(|n| *n < u64::MAX)
            .ok_or("invalid task revision")?;
        let items = snapshot["todos"].as_array().ok_or("invalid task list")?;
        if items.len() > 256
            || items.iter().any(|t| {
                field(t, "id").is_empty()
                    || field(t, "content").is_empty()
                    || field(t, "content").chars().count() > 4000
                    || !STATES.contains(&field(t, "status"))
                    || t.get("parent").is_some_and(|p| !p.is_string())
            })
        {
            return Err("invalid stored task");
        }
        let mut checked = items.clone();
        settle(&mut checked);
        if &checked != items {
            return Err("inconsistent task hierarchy");
        }
        Ok(Self {
            items: checked,
            revision,
        })
    }
}

pub fn lookup_status_markers(key: &str) -> Option<&'static str> {
    match key {
        "completed" => Some("[x]"),
        "in_progress" => Some("[>]"),
        "pending" => Some("[ ]"),
        "cancelled" => Some("[~]"),
        _ => None,
    }
}

crate::native::inputs::fields! {
    Args {
        merge => false,
        todos,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        content => "",
        id => "",
        status => "pending",
    }
    Node {
        parent,
    }
}

pub const MAX_TODO_CONTENT_CHARS: usize = 4000;
pub const MAX_TODO_ITEMS: usize = 256;
pub const MAX_TODO_RESULT_CHARS: usize = 512_000;

crate::native::inputs::required! {
    Item {
        content,
        id,
        parent,
        status,
    }
    Node {
        id,
        parent,
    }
    Validated {
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    RawArgs {
        todo ["todo"],
    }
    Statuses {
        in_progress ["in_progress"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        store,
    }
}

crate::native::inputs::edits! {
    Cur {
        pop_parent remove ["parent"] => null,
    }
    Item {
        pop_parent remove ["parent"] => null,
    }
}

crate::native::inputs::assign! {
    Cur {
        set_content ["content"],
        set_parent ["parent"],
        set_status ["status"],
    }
    Result {
        set_not_saved ["not_saved"],
        set_parent ["parent"],
    }
}

crate::native::inputs::checks! {
    Item {
        has_parent ["parent"] truthy,
    }
    Node {
        has_parent ["parent"] truthy,
    }
}

crate::native::inputs::normalized! {
    Item {
        content_strip ["content"] trim true false => "",
        id_strip ["id"] trim true false => "",
        parent_strip ["parent"] trim true true => "",
        status_strip_lower ["status"] trim_lower true false => "pending",
    }
}
