//! Profile-scoped lifecycle calls. Only the host's explicitly registered hooks run.
use serde_json::Value;
use std::{future::Future, pin::Pin};

pub type Results = Result<Vec<Value>, String>;
pub type HookFuture<'a> = Pin<Box<dyn Future<Output = Results> + 'a>>;

pub trait Lifecycle {
    fn safe_worker(&self) -> bool;
    fn observe(&self, hook: &str, args: &Value) -> Result<(), String>;
    fn plugins(&self, hook: &str, args: &Value) -> Results;
    fn plugins_async<'a>(&'a self, hook: &'a str, args: &'a Value) -> HookFuture<'a> {
        Box::pin(async move { self.plugins(hook, args) })
    }
    fn handles_hook(&self, hook: &str) -> Result<bool, String>;
    fn has_plugin_hook(&self, hook: &str) -> bool;
    /// A cached observer lookup. No config reads or plugin loading.
    fn observer_nowait(&self, hook: &str) -> bool;
    /// False when the active profile is not loaded yet.
    fn plugin_unused_nowait(&self, hook: &str) -> bool;
    fn finalize_conversation(&self, session_id: &str) -> Result<(), String>;
}

pub fn invoke_hook(host: &dyn Lifecycle, hook: &str, args: &Value) -> Results {
    if host.safe_worker() {
        return Ok(Vec::new());
    }
    let _ = host.observe(hook, args);
    host.plugins(hook, args)
}

pub async fn ainvoke_hook(host: &dyn Lifecycle, hook: &str, args: &Value) -> Results {
    if host.safe_worker() {
        return Ok(Vec::new());
    }
    let _ = host.observe(hook, args);
    host.plugins_async(hook, args).await
}

pub fn has_hook(host: &dyn Lifecycle, hook: &str) -> bool {
    !host.safe_worker() && (host.handles_hook(hook).unwrap_or(false) || host.has_plugin_hook(hook))
}

pub fn hook_known_unused(host: &dyn Lifecycle, hook: &str) -> bool {
    host.safe_worker() || (!host.observer_nowait(hook) && host.plugin_unused_nowait(hook))
}

pub fn session_end_messages(results: &[Value]) -> Vec<String> {
    results
        .iter()
        .filter_map(|v| v.get("message").unwrap_or(v).as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn finalize_session(host: &dyn Lifecycle, args: &Value) -> Results {
    const HOOK: &str = "on_session_finalize";
    if host.safe_worker() {
        return Ok(Vec::new());
    }
    let _ = host.observe(HOOK, args);
    if let Some(id) = args["session_id"].as_str().filter(|s| !s.is_empty()) {
        let _ = host.finalize_conversation(id);
    }
    host.plugins(HOOK, args)
}

crate::native::inputs::fields! {
    Kwargs {
        session_id || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Host(bool, RefCell<Vec<&'static str>>);

    impl Lifecycle for Host {
        fn safe_worker(&self) -> bool {
            self.0
        }
        fn observe(&self, _: &str, _: &Value) -> Result<(), String> {
            self.1.borrow_mut().push("observer");
            Err("observer unavailable".into())
        }
        fn plugins(&self, _: &str, _: &Value) -> Results {
            self.1.borrow_mut().push("plugins");
            Ok(vec![
                json!(" x "),
                json!({"message":" y "}),
                json!(" "),
                json!(2),
            ])
        }
        fn handles_hook(&self, _: &str) -> Result<bool, String> {
            Err("unavailable".into())
        }
        fn has_plugin_hook(&self, _: &str) -> bool {
            true
        }
        fn observer_nowait(&self, _: &str) -> bool {
            false
        }
        fn plugin_unused_nowait(&self, _: &str) -> bool {
            false
        }
        fn finalize_conversation(&self, id: &str) -> Result<(), String> {
            assert_eq!(id, "s");
            self.1.borrow_mut().push("close");
            Err("already closed".into())
        }
    }

    #[test]
    fn finalize_is_ordered_and_observer_failure_is_nonfatal() {
        let h = Host::default();
        let result = finalize_session(&h, &json!({"session_id":"s"})).unwrap();
        assert_eq!(session_end_messages(&result), ["x", "y"]);
        assert_eq!(&*h.1.borrow(), &["observer", "close", "plugins"]);
        assert!(has_hook(&h, "hook"));
        assert!(!hook_known_unused(&h, "hook"));
    }

    #[test]
    fn safe_worker_skips_observers_and_plugins() {
        let h = Host(true, RefCell::default());
        assert!(hook_known_unused(&h, "hook"));
        assert!(!has_hook(&h, "hook"));
        assert!(invoke_hook(&h, "hook", &Value::Null).unwrap().is_empty());
        assert!(finalize_session(&h, &Value::Null).unwrap().is_empty());
        assert!(h.1.borrow().is_empty());
    }
}
