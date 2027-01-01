//! Typed compatibility boundary for agents that only expose soft interrupt.
use std::sync::Arc;
pub trait InterruptTarget: Send + Sync {
    fn interrupt(&self, _message: Option<&str>, _tool_reason: Option<&str>) -> bool {
        false
    }
    fn hard_interrupt(&self, message: Option<&str>, tool_reason: Option<&str>) -> bool {
        self.interrupt(message, tool_reason)
    }
    fn active_children(&self) -> Vec<Arc<dyn InterruptTarget>> {
        vec![]
    }
}
pub fn request_hard_interrupt(
    agent: &dyn InterruptTarget,
    message: Option<&str>,
    tool_reason: Option<&str>,
) -> bool {
    agent.hard_interrupt(message, tool_reason)
}
pub fn request_children_hard_interrupt(agent: &dyn InterruptTarget) {
    for child in agent.active_children() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            request_hard_interrupt(child.as_ref(), None, None)
        }));
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_tool_reason ["tool_reason"],
    }
}
