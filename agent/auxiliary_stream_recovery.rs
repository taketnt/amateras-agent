//! Determine whether a host may offer an explicit same-provider stream retry.
//! No credential handling, stream opening, or secondary inference occurs here.
use serde_json::Value;

#[derive(Debug, Default)]
pub struct StreamRecovery {
    started: bool,
    offered: bool,
}

impl StreamRecovery {
    pub fn observe_chunk(&mut self) {
        self.started = true;
    }

    pub fn prepare_same_provider_retry(
        &mut self,
        provider: &str,
        retry_provider: &str,
        explicit_key: bool,
        recoverable: bool,
        original: &Value,
        mut rebuilt: Value,
    ) -> Option<Value> {
        let provider = provider.trim().to_ascii_lowercase();
        if self.started
            || self.offered
            || explicit_key
            || !recoverable
            || provider.is_empty()
            || provider.starts_with("nous")
            || !provider.eq_ignore_ascii_case(retry_provider.trim())
        {
            return None;
        }
        let body = rebuilt.as_object_mut()?;
        for key in ["stream", "stream_options"] {
            if let Some(v) = original.get(key) {
                body.insert(key.to_owned(), v.clone());
            }
        }
        self.offered = true;
        Some(rebuilt)
    }
}

crate::native::inputs::fields! {
    Kwargs {
        model,
    }
}

crate::native::inputs::required! {
    Kw {
        resolved_provider,
    }
    RetryKwargs {
        main_runtime,
    }
}
