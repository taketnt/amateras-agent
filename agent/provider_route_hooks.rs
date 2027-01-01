//! Route probes are optional. A failing hook is not retried for the same input on this visit.
use std::collections::BTreeSet;
pub fn model_forces_max_completion_tokens(model: &str) -> bool {
    let bare = model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    ["gpt-4o", "gpt-4.1", "gpt-5", "o1", "o3", "o4"]
        .iter()
        .any(|p| bare.starts_with(p))
}
#[derive(Default)]
pub struct Probes(BTreeSet<(String, String)>);
impl Probes {
    pub fn ask<T>(
        &mut self,
        hook: &str,
        model: &str,
        probe: impl FnOnce() -> Result<Option<T>, String>,
    ) -> Option<T> {
        let key = (hook.to_string(), model.to_string());
        if self.0.contains(&key) {
            return None;
        }
        match probe() {
            Ok(v) => v,
            Err(_) => {
                self.0.insert(key);
                None
            }
        }
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
}

pub fn matches_pure_hooks(value: &str) -> bool {
    matches!(
        value,
        "request_headers"
            | "max_tokens_param"
            | "reasoning_payload"
            | "replays_function_thought_signature"
    )
}

crate::native::inputs::fields! {
    Kwargs {
        base_url || "",
    }
}

pub const PURE_MEMO_MAX: usize = 512;
