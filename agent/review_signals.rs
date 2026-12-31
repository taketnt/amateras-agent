use std::collections::BTreeSet;
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewSignals {
    pub memory: bool,
    pub skills: bool,
}
#[derive(Default)]
pub struct Counters {
    pub user_turns: u64,
    pub tool_iterations: u64,
    pub memory_interval: u64,
    pub skill_interval: u64,
}
impl Counters {
    pub fn due(&self, tools: &BTreeSet<String>, memory_available: bool) -> ReviewSignals {
        ReviewSignals {
            memory: memory_available
                && self.memory_interval > 0
                && self.user_turns >= self.memory_interval
                && tools.contains("memory"),
            skills: self.skill_interval > 0
                && self.tool_iterations >= self.skill_interval
                && tools.contains("skill_manage"),
        }
    }
    pub fn acknowledge(&mut self, done: ReviewSignals) {
        if done.memory {
            self.user_turns = 0
        }
        if done.skills {
            self.tool_iterations = 0
        }
    }
}
pub fn background_review_enabled(skip: bool, delegation_depth: u32, setting: Option<bool>) -> bool {
    !skip && delegation_depth == 0 && setting.unwrap_or(true)
}
