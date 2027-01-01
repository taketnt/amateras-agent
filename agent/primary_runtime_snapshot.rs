use serde_json::{json, Value};
/// Keep credential ownership stable across a model switch. Keys remain in the host vault.
pub struct RuntimeSnapshot {
    pub route: Value,
    owner: String,
    entry: Option<String>,
}
impl RuntimeSnapshot {
    pub fn capture(
        agent: &Value,
        compressor: &Value,
        owner: String,
        entry: Option<String>,
    ) -> Self {
        let mut route = json!({});
        for key in [
            "model",
            "provider",
            "requested_provider",
            "base_url",
            "api_mode",
            "use_prompt_caching",
            "use_native_cache_layout",
            "reasoning_echo_flag",
            "reasoning_config",
            "runtime_capabilities",
        ] {
            if let Some(v) = agent.get(key) {
                route[key] = v.clone()
            }
        }
        for k in [
            "model",
            "provider",
            "base_url",
            "api_mode",
            "context_length",
            "threshold_tokens",
        ] {
            route[format!("compressor_{k}")] = compressor
                .get(k)
                .or_else(|| agent.get(k))
                .cloned()
                .unwrap_or_else(|| json!(0));
        }
        Self {
            route,
            owner,
            entry,
        }
    }
    pub fn live_pool_entry<'a>(
        &self,
        pool_owner: &str,
        rotated: bool,
        ids: &'a [String],
    ) -> Option<&'a str> {
        if !rotated || self.owner.is_empty() || self.owner != pool_owner {
            return None;
        }
        let wanted = self.entry.as_deref().filter(|s| !s.is_empty())?;
        ids.iter()
            .find(|id| id.as_str() == wanted)
            .map(String::as_str)
    }
}

crate::native::inputs::required! {
    Owner {
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Rt {
        base_url,
        provider,
    }
}
