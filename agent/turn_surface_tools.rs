use serde_json::Value;
use std::collections::HashSet;
fn name(tool: &Value) -> Option<&str> {
    tool["function"]["name"].as_str()
}
#[derive(Default)]
pub struct TurnSurfaceTools {
    pending: bool,
    active: bool,
    added: Vec<Value>,
}
impl TurnSurfaceTools {
    pub fn mark_hud_turn(&mut self, hud: bool) {
        self.pending = hud
    }
    fn hud(direct: &[Value], deferrable: &[Value]) -> Vec<Value> {
        let direct = direct.iter().filter_map(name).collect::<HashSet<_>>();
        if direct.contains("computer_use") || !direct.contains("tool_call") {
            return vec![];
        }
        deferrable
            .iter()
            .find(|d| name(d) == Some("computer_use"))
            .cloned()
            .into_iter()
            .collect()
    }
    pub fn pending_turn_tool_names(
        &self,
        direct: &[Value],
        allowed_deferred: &[Value],
    ) -> HashSet<String> {
        if !self.pending {
            return HashSet::new();
        }
        Self::hud(direct, allowed_deferred)
            .iter()
            .filter_map(name)
            .map(String::from)
            .collect()
    }
    pub fn bind_turn_tools(&mut self, direct: &[Value], allowed_deferred: &[Value]) {
        self.active = std::mem::take(&mut self.pending);
        self.rebind_turn_tools(direct, allowed_deferred)
    }
    pub fn rebind_turn_tools(&mut self, direct: &[Value], allowed_deferred: &[Value]) {
        self.added = if self.active {
            Self::hud(direct, allowed_deferred)
        } else {
            vec![]
        }
    }
    pub fn request_tools(&self, own: &[Value]) -> Vec<Value> {
        own.iter()
            .chain(
                self.added
                    .iter()
                    .filter(|v| !own.iter().any(|o| name(o) == name(v))),
            )
            .cloned()
            .collect()
    }
    pub fn request_tool_names(&self, own: &[Value]) -> HashSet<String> {
        own.iter()
            .chain(&self.added)
            .filter_map(name)
            .map(str::to_owned)
            .collect()
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Tool {
        function || {},
    }
}
