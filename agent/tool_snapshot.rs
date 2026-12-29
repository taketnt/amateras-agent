use super::{
    cache_bounds::publish_lru,
    frozen_value::{freeze, Frozen},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
};
pub const MAX_PINNED: usize = 4096;
fn name(v: &Value) -> Option<&str> {
    v["function"]["name"].as_str().filter(|s| !s.is_empty())
}
pub fn agent_tool_names(defs: &[Value]) -> Vec<String> {
    defs.iter().filter_map(name).map(str::to_owned).collect()
}
pub fn tool_defs_content_changed(previous: &[Value], fresh: &[Value]) -> bool {
    previous != fresh
}
pub fn merge_preserving_prefix(
    current: &[Value],
    fresh: &[Value],
    registered: &HashSet<String>,
    held: &HashSet<String>,
) -> Vec<Value> {
    let mut available: HashMap<_, _> = fresh.iter().filter_map(|d| Some((name(d)?, d))).collect();
    let mut out = Vec::new();
    for d in current {
        let Some(n) = name(d) else { continue };
        if available.remove(n).is_some()
            || matches!(n, "tool_call" | "tool_search" | "tool_describe")
            || registered.contains(n)
        {
            out.push(d.clone())
        }
    }
    for d in fresh {
        if let Some(n) = name(d) {
            if let Some(last) = available.remove(n) {
                if !held.contains(n) {
                    out.push(last.clone())
                }
            }
        }
    }
    out
}
/// Caller supplies only registered and currently permitted definitions.
pub fn pinned_tool_defs(
    saved: &Value,
    fresh: &[Value],
    version: &str,
    keep_bytes: bool,
) -> Vec<Value> {
    let same = saved["version"].as_str() == Some(version);
    let items = saved.get("tools").unwrap_or(saved);
    let by_name: HashMap<_, _> = fresh.iter().filter_map(|d| Some((name(d)?, d))).collect();
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let n = item.as_str().or_else(|| name(item))?;
            let current = *by_name.get(n)?;
            Some(if item.is_object() && (same || keep_bytes) {
                item.clone()
            } else {
                current.clone()
            })
        })
        .collect()
}
#[derive(Clone, Default)]
pub struct ToolSnapshot {
    tools: Vec<Value>,
    generation: u64,
}
impl ToolSnapshot {
    pub fn tools(&self) -> &[Value] {
        &self.tools
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn pin(&self, version: &str) -> Value {
        json!({"version":version,"tools":self.tools})
    }
    /// Publish atomically. A failed pin leaves the prior generation intact.
    pub fn publish(
        &mut self,
        tools: Vec<Value>,
        persist: impl FnOnce(&Self) -> Result<(), String>,
    ) -> Result<bool, String> {
        let names = agent_tool_names(&tools);
        if names.len() != tools.len() || names.iter().collect::<HashSet<_>>().len() != names.len() {
            return Err("invalid or duplicate tool definition".into());
        }
        if !tool_defs_content_changed(&self.tools, &tools) {
            return Ok(false);
        }
        let next = Self {
            tools,
            generation: self
                .generation
                .checked_add(1)
                .ok_or("tool generation overflow")?,
        };
        persist(&next)?;
        *self = next;
        Ok(true)
    }
}
type PinRecord = ((PathBuf, String), (u64, Frozen));
#[derive(Default)]
pub struct PinnedSnapshots(VecDeque<PinRecord>);
impl PinnedSnapshots {
    pub fn record(&mut self, home: PathBuf, session: String, generation: u64, selection: &Value) {
        publish_lru(
            &mut self.0,
            (home, session),
            (generation, freeze(selection)),
            MAX_PINNED,
        );
    }
    pub fn matches(
        &self,
        home: &std::path::Path,
        session: &str,
        generation: u64,
        selection: &Value,
    ) -> bool {
        self.0
            .iter()
            .rev()
            .find(|((h, s), _)| h == home && s == session)
            .is_some_and(|(_, (g, sel))| *g == generation && *sel == freeze(selection))
    }
}
