use serde_json::{json, Value};
#[derive(Default, Debug, Clone)]
pub struct ToolTally {
    pub attempted: usize,
    pub refused: usize,
    pub not_started: usize,
    pub refused_names: Vec<String>,
    pub unsaved_after_run: bool,
}
pub fn guard_refused(name: &str, result: &str) -> bool {
    if name != "terminal"
        || result.chars().take(65536).count() >= 65536
        || !result.trim_start().starts_with('{')
    {
        return false;
    }
    let Ok(v) = serde_json::from_str::<Value>(result) else {
        return false;
    };
    v["output"] == ""
        && matches!(v["exit_code"].as_i64(), Some(-1 | 1))
        && v.get("error").is_some()
        && (matches!(v["status"].as_str(), Some("blocked" | "pending_approval"))
            || v["approval_pending"] == true)
}
impl ToolTally {
    pub fn reset(&mut self) {
        *self = Self::default()
    }
    pub fn may_have_run(&self) -> bool {
        self.attempted > self.refused + self.not_started
    }
    pub fn note_unsaved_round(&mut self) {
        self.unsaved_after_run = self.may_have_run()
    }
    pub fn count_attempt(&mut self) {
        self.attempted += 1
    }
    pub fn count_not_started(&mut self) {
        self.not_started += 1
    }
    pub fn note_result(&mut self, name: &str, blocked: bool, result: &str) {
        if blocked || guard_refused(name, result) {
            self.refused += 1;
            if self.refused_names.len() < 5 && !self.refused_names.iter().any(|n| n == name) {
                self.refused_names.push(name.into())
            }
        }
    }
    pub fn export(&self, result: &mut Value) {
        if self.attempted == 0 {
            return;
        }
        if let Some(m) = result.as_object_mut() {
            m.insert("tool_calls_attempted".into(), self.attempted.into());
            m.insert("tool_calls_refused".into(), self.refused.into());
            m.insert("tool_calls_refused_names".into(), json!(self.refused_names));
            m.entry("tools_may_have_run")
                .or_insert(self.may_have_run().into());
        }
    }
}

crate::native::inputs::fields! {
    Body {
        approval_pending,
        exit_code,
        output,
        status,
    }
}

crate::native::inputs::required! {
    Kwargs {
        function_name,
    }
    Tally {
        attempted,
        not_started,
        refused,
        refused_names,
        unsaved_after_run,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Body {
        error ["error"],
    }
}

crate::native::inputs::assign! {
    Tally {
        set_unsaved_after_run ["unsaved_after_run"],
    }
}

crate::native::inputs::checks! {
    Body {
        approval_pending_is_true ["approval_pending"] eq => true,
        output_is_empty_string ["output"] eq => "",
    }
}
