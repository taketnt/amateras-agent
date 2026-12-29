//! Dispatch a plugin prompt once, within the manager's immutable profile.
use crate::gateway::{
    plugin_keyless_inject::Keyless, run_plugin_injection::Injection,
    session_context::SessionContext, webhook_targets::is_known_platform,
};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalQueue {
    Interrupt,
    PendingInput,
}

pub enum Destination<'a> {
    Existing(Injection<'a>),
    Calling(Keyless<'a>),
    Origin {
        home: &'a Path,
        origin: &'a Value,
        plugin_id: &'a str,
        content: &'a str,
        nonce: &'a str,
    },
}

pub trait InjectionHost {
    fn cli_queue(&self) -> Option<LocalQueue> {
        None
    }

    fn enqueue_local(&mut self, _queue: LocalQueue, _plugin: &str, _message: &str) -> bool {
        false
    }

    fn gateway_allowed(&self, home: &Path, plugin: &str) -> bool;
    fn has_gateway(&self) -> bool;

    /// A miss permits gateway fallback. A scheduling error is final.
    fn schedule_viewer(&mut self, _request: &Injection<'_>) -> Result<bool, String> {
        Ok(false)
    }

    /// The host must check route ownership and use normal admission for this profile.
    fn schedule_gateway(&mut self, target: Destination<'_>) -> Result<bool, String>;
}

pub struct PluginContext<'a> {
    pub plugin_id: &'a str,
    pub home: &'a Path,
    pub session: &'a SessionContext,
}

pub fn inject_plugin_message(
    host: &mut dyn InjectionHost,
    ctx: &PluginContext<'_>,
    content: &str,
    role: &str,
    session_key: Option<&str>,
    origin: Option<&Value>,
    nonce: &str,
) -> bool {
    if ctx.plugin_id.trim().is_empty() || ctx.home.as_os_str().is_empty() {
        return false;
    }
    let message = if role == "user" {
        content.to_owned()
    } else {
        format!("[{role}] {content}")
    };
    if origin.is_none() {
        if let Some(queue) = host.cli_queue() {
            return host.enqueue_local(queue, ctx.plugin_id, &message);
        }
    }
    let key = session_key.filter(|key| !key.is_empty());
    if (key.is_some() && origin.is_some())
        || (key.is_none() && origin.is_none() && !host.has_gateway())
        || nonce.trim().is_empty()
        || !host.gateway_allowed(ctx.home, ctx.plugin_id)
    {
        return false;
    }
    let target = if let Some(origin) = origin {
        if !origin["platform"].as_str().is_some_and(is_known_platform) {
            return false;
        }
        Destination::Origin {
            home: ctx.home,
            origin,
            plugin_id: ctx.plugin_id,
            content: &message,
            nonce,
        }
    } else if let Some(session_key) = key {
        let request = Injection {
            home: ctx.home,
            plugin_id: ctx.plugin_id,
            session_key,
            content: &message,
            nonce,
        };
        match host.schedule_viewer(&request) {
            Ok(true) => return true,
            Err(_) => return false,
            Ok(false) => Destination::Existing(request),
        }
    } else {
        Destination::Calling(Keyless {
            home: ctx.home,
            calling_key: ctx.session.bound_session_key(),
            plugin_id: ctx.plugin_id,
            content: &message,
            nonce,
        })
    };
    host.has_gateway() && host.schedule_gateway(target).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Host {
        cli: Option<LocalQueue>,
        viewer: Option<Result<bool, String>>,
        allowed: bool,
        calls: Vec<String>,
    }

    impl InjectionHost for Host {
        fn cli_queue(&self) -> Option<LocalQueue> {
            self.cli
        }

        fn enqueue_local(&mut self, queue: LocalQueue, _: &str, message: &str) -> bool {
            self.calls.push(format!("{queue:?} {message}"));
            true
        }

        fn gateway_allowed(&self, home: &Path, plugin: &str) -> bool {
            self.allowed && home == Path::new("/profile") && plugin == "example"
        }

        fn has_gateway(&self) -> bool {
            true
        }

        fn schedule_viewer(&mut self, _: &Injection<'_>) -> Result<bool, String> {
            self.viewer.take().unwrap_or(Ok(false))
        }

        fn schedule_gateway(&mut self, target: Destination<'_>) -> Result<bool, String> {
            self.calls.push(match target {
                Destination::Existing(v) => format!("existing {}", v.session_key),
                Destination::Calling(v) => format!("calling {}", v.calling_key),
                Destination::Origin { origin, .. } => format!("origin {}", origin["platform"]),
            });
            Ok(true)
        }
    }

    #[test]
    fn gateway_routes_and_viewer_errors_do_not_duplicate() {
        let session = SessionContext::default().scoped_session_key("bound");
        let ctx = PluginContext {
            plugin_id: "example",
            home: Path::new("/profile"),
            session: &session,
        };
        let send = |host: &mut Host, key: Option<&str>, origin: Option<&Value>| {
            inject_plugin_message(host, &ctx, "hi", "user", key, origin, "nonce")
        };
        let mut host = Host::default();
        assert!(!send(&mut host, Some("key"), None));
        host.allowed = true;
        host.viewer = Some(Err("failed".into()));
        assert!(!send(&mut host, Some("key"), None));
        host.viewer = Some(Ok(true));
        assert!(send(&mut host, Some("key"), None));
        assert!(host.calls.is_empty());
        assert!(send(&mut host, Some("key"), None));
        assert!(send(&mut host, None, None));
        let origin = json!({"platform":"slack","chat_id":"C1"});
        assert!(!send(&mut host, Some("key"), Some(&origin)));
        assert!(!send(&mut host, None, Some(&json!({"platform":"other"}))));
        host.cli = Some(LocalQueue::Interrupt);
        assert!(send(&mut host, None, Some(&origin)));
        assert!(inject_plugin_message(
            &mut host, &ctx, "hi", "notice", None, None, "nonce"
        ));
        assert_eq!(
            host.calls,
            [
                "existing key",
                "calling bound",
                "origin \"slack\"",
                "Interrupt [notice] hi"
            ]
        );
    }
}
