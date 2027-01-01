use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const FRAME_TREE_MAX_ENTRIES: usize = 30;
pub const FRAME_TREE_MAX_OOPIF_DEPTH: usize = 2;
#[derive(Default)]
struct FrameInfo {
    id: String,
    parent: Option<String>,
    oopif: bool,
    session: Option<String>,
    url: String,
    origin: String,
    name: String,
}
impl FrameInfo {
    fn view(&self) -> Value {
        let mut out =
            json!({"frame_id":self.id,"url":self.url,"origin":self.origin,"is_oopif":self.oopif});
        if let Some(v) = &self.parent {
            out["parent_frame_id"] = json!(v);
        }
        if let Some(v) = &self.session {
            out["session_id"] = json!(v);
        }
        if !self.name.is_empty() {
            out["name"] = json!(self.name);
        }
        out
    }
}
#[derive(Default)]
pub struct Frames {
    items: Vec<FrameInfo>,
    documents: BTreeMap<String, u64>,
}
fn string(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
impl Frames {
    fn entry(&mut self, id: &str, session: &str) -> &mut FrameInfo {
        let index = self
            .items
            .iter()
            .position(|f| f.id == id)
            .unwrap_or_else(|| {
                self.items.push(FrameInfo {
                    id: id.into(),
                    session: Some(session.into()),
                    ..Default::default()
                });
                self.items.len() - 1
            });
        &mut self.items[index]
    }
    pub fn document(&self, session: &str) -> u64 {
        self.documents.get(session).copied().unwrap_or(0)
    }
    /// URL, origin and title are reduced by the trusted local display filter before storage.
    pub fn event(
        &mut self,
        method: &str,
        p: &Value,
        session: &str,
        redact: impl Fn(&str) -> String,
    ) -> Option<()> {
        match method {
            "Page.frameAttached" => {
                let f = self.entry(string(&p["frameId"])?, session);
                f.parent = string(&p["parentFrameId"]).map(str::to_owned);
            }
            "Page.frameNavigated" => {
                let row = &p["frame"];
                let parent = string(&row["parentId"]);
                if parent.is_none() && !session.is_empty() {
                    let generation = self.documents.entry(session.to_owned()).or_default();
                    *generation = generation.checked_add(1)?;
                }
                let f = self.entry(string(&row["id"])?, session);
                if let Some(id) = parent {
                    f.parent = Some(id.into());
                }
                f.url = redact(string(&row["url"]).unwrap_or_default());
                f.origin = redact(
                    string(&row["securityOrigin"])
                        .or_else(|| string(&row["origin"]))
                        .unwrap_or_default(),
                );
                if let Some(name) = string(&row["name"]) {
                    f.name = redact(name);
                }
            }
            "Page.frameDetached" => {
                let id = string(&p["frameId"])?;
                if !string(&p["reason"]).is_some_and(|v| v.eq_ignore_ascii_case("swap")) {
                    self.items
                        .retain(|f| f.id != id || f.oopif && f.session.is_some());
                }
            }
            "Target.attachedToTarget" => {
                let t = &p["targetInfo"];
                if t["type"] != "iframe" {
                    return None;
                }
                let sid = string(&p["sessionId"])?;
                let f = self.entry(string(&t["targetId"])?, sid);
                f.session = Some(sid.into());
                f.oopif = true;
                f.url = redact(string(&t["url"]).unwrap_or_default());
                f.origin.clear();
                if let Some(name) = string(&t["title"]) {
                    f.name = redact(name);
                }
            }
            "Target.detachedFromTarget" => {
                let sid = string(&p["sessionId"])?;
                for f in &mut self.items {
                    if f.session.as_deref() == Some(sid) {
                        f.session = None;
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }
    pub fn tree(&self) -> Value {
        let Some(top) = self
            .items
            .iter()
            .filter(|f| f.parent.is_none())
            .min_by_key(|f| f.oopif)
        else {
            return json!({"top":null,"children":[],"truncated":false});
        };
        let mut queue = VecDeque::from([(top, 0usize)]);
        let mut visited = BTreeSet::new();
        let mut children = Vec::new();
        let mut truncated = false;
        while let Some((f, depth)) = queue.pop_front() {
            if !visited.insert(f.id.as_str()) {
                continue;
            }
            if children.len() >= FRAME_TREE_MAX_ENTRIES {
                truncated = true;
                break;
            }
            if f.oopif && depth > FRAME_TREE_MAX_OOPIF_DEPTH {
                truncated = true;
                continue;
            }
            if depth > 0 {
                children.push(f.view());
            }
            for child in &self.items {
                if child.parent.as_deref() == Some(f.id.as_str()) {
                    queue.push_back((child, depth + 1));
                }
            }
        }
        json!({"top":top.view(),"children":children,"truncated":truncated})
    }
}

crate::native::inputs::fields! {
    Params {
        frame || {},
        frame_id ["frameId"],
        parent_frame_id ["parentFrameId"],
        reason || "remove",
        session_id ["sessionId"],
        target_info ["targetInfo"] || {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        target_id ["targetId"],
        title,
        type_field ["type"],
        url || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        id,
        name,
        origin || "",
        parent_id ["parentId"],
        url || "",
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Frame {
        securityorigin_or_origin ["securityOrigin", "origin"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Frame {
        security_origin ["securityOrigin"],
    }
}

crate::native::inputs::normalized! {
    Params {
        reason_lower ["reason"] lower true true => "remove",
    }
}
