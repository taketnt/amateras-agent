pub fn declared_deadline_floor(declared: Option<f64>) -> Option<f64> {
    declared.map(|d| d + 5.0)
}
pub fn deadline_with_floor(generic: Option<f64>, floor: Option<f64>) -> Option<f64> {
    match (generic, floor) {
        (Some(g), Some(f)) => Some(g.max(f)),
        _ => generic,
    }
}
pub fn batch_deadline(
    generic: Option<f64>,
    parsed_floors: impl IntoIterator<Item = Option<f64>>,
) -> Option<f64> {
    parsed_floors.into_iter().fold(generic, |g, f| {
        deadline_with_floor(g, declared_deadline_floor(f))
    })
}

use super::{deadline::resolve_timeout, tool_executor::DEFAULT_CONCURRENT_TOOL_TIMEOUT};
use crate::tools::registry::ToolRegistry;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolTimeouts {
    pub concurrent: Option<Duration>,
    pub sequential: Option<Duration>,
}
impl Default for ToolTimeouts {
    fn default() -> Self {
        Self::uniform(Some(DEFAULT_CONCURRENT_TOOL_TIMEOUT))
    }
}
impl ToolTimeouts {
    pub fn uniform(timeout: Option<Duration>) -> Self {
        Self {
            concurrent: timeout,
            sequential: timeout,
        }
    }
    pub fn from_config(config: &Value, legacy: Option<&str>) -> Self {
        let batch = resolve_timeout(
            config,
            "tools.concurrent_batch",
            Some(DEFAULT_CONCURRENT_TOOL_TIMEOUT.as_secs_f64()),
            legacy,
        );
        let single = resolve_timeout(config, "tools.sequential_call", batch, None);
        Self {
            concurrent: batch.map(Duration::from_secs_f64),
            sequential: single.map(Duration::from_secs_f64),
        }
    }
    pub fn extended(self, transport: Option<Duration>) -> bool {
        self.concurrent
            .zip(transport)
            .is_some_and(|(base, own)| own > base)
    }
    pub fn for_call(
        self,
        parallel: bool,
        name: &str,
        args: &Value,
        registry: Option<(&ToolRegistry, &str)>,
    ) -> Option<Duration> {
        if !parallel && (super::tool_dispatch_helpers::interactive(name) || name == "delegate_task")
        {
            return None;
        }
        let base = if parallel {
            self.concurrent
        } else {
            self.sequential
        }?;
        let Some((registry, session)) = registry else {
            return Some(base);
        };
        let transport = registry
            .get_entry(name, session)
            .and_then(|entry| entry.execution_timeout);
        let floor = registry
            .get_deadline_floor(name, session, args)
            .map(|d| d.saturating_add(Duration::from_secs(5)));
        Some(
            base.max(transport.unwrap_or_default())
                .max(floor.unwrap_or_default()),
        )
    }
}

pub const DECLARED_DEADLINE_GRACE_S: f64 = 5.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::registry::{Owner, ToolEntry};
    use serde_json::json;
    use std::sync::Arc;

    fn entry() -> ToolEntry {
        ToolEntry::new("run", "test", json!({}), Owner::Builtin, |_| String::new())
    }
    fn secs(n: u64) -> Option<Duration> {
        Some(Duration::from_secs(n))
    }
    #[test]
    fn configured_concurrent_has_priority_and_single_inherits() {
        let cfg = json!({"timeouts":{"tools":{"concurrent_batch":"12.5"}}});
        let limits = ToolTimeouts::from_config(&cfg, Some("8"));
        assert_eq!(
            limits,
            ToolTimeouts::uniform(Some(Duration::from_millis(12500)))
        );
        assert_eq!(
            ToolTimeouts::from_config(&Value::Null, None),
            ToolTimeouts::uniform(secs(420))
        );
    }
    #[test]
    fn sequential_override_remains_independent() {
        let cfg = json!({"timeouts":{"tools":{"sequential_call":31}}});
        assert_eq!(
            ToolTimeouts::from_config(&cfg, Some("0")),
            ToolTimeouts {
                concurrent: None,
                sequential: secs(31)
            }
        );
        let cfg = json!({"timeouts":{"tools":{"sequential_call":-1,"concurrent_batch":"bad"}}});
        assert_eq!(
            ToolTimeouts::from_config(&cfg, Some("10")),
            ToolTimeouts {
                concurrent: secs(10),
                sequential: None
            }
        );
    }
    #[test]
    fn disabled_generic_never_invokes_declaration() {
        let mut r = ToolRegistry::default();
        let mut e = entry();
        let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let called = hit.clone();
        e.deadline_floor = Some(Arc::new(move |_| {
            called.store(true, std::sync::atomic::Ordering::Release);
            Duration::from_secs(30)
        }));
        e.execution_timeout = secs(60);
        r.register(None, e, false).unwrap();
        for parallel in [true, false] {
            assert_eq!(
                ToolTimeouts::uniform(None).for_call(parallel, "run", &json!({}), Some((&r, "s"))),
                None
            )
        }
        assert!(!hit.load(std::sync::atomic::Ordering::Acquire));
    }
    #[test]
    fn longest_declared_floor_and_grace() {
        assert_eq!(
            batch_deadline(Some(15.), [Some(3.), None, Some(23.)]),
            Some(28.)
        );
        assert_eq!(batch_deadline(None, [Some(50.)]), None);
        assert_eq!(deadline_with_floor(Some(60.), Some(15.)), Some(60.));
        assert_eq!(declared_deadline_floor(None), None);
    }
    #[test]
    fn floor_uses_arguments_and_session() {
        let mut r = ToolRegistry::default();
        let mut e = entry();
        e.deadline_floor = Some(Arc::new(|v| {
            Duration::from_secs(v["seconds"].as_u64().unwrap_or(0))
        }));
        r.register(Some("s"), e, false).unwrap();
        let l = ToolTimeouts::uniform(secs(4));
        let args = json!({"seconds":20});
        assert_eq!(l.for_call(true, "run", &args, Some((&r, "s"))), secs(25));
        assert_eq!(
            l.for_call(false, "run", &args, Some((&r, "other"))),
            secs(4)
        );
        assert_eq!(
            l.for_call(false, "run", &Value::Null, Some((&r, "s"))),
            secs(4)
        );
    }
    #[test]
    fn plugin_panic_does_not_remove_transport_limit() {
        let mut r = ToolRegistry::default();
        let mut e = entry();
        e.execution_timeout = secs(120);
        e.deadline_floor = Some(Arc::new(|_| panic!("bad declaration")));
        r.register(None, e, false).unwrap();
        let l = ToolTimeouts::uniform(secs(10));
        assert_eq!(
            l.for_call(false, "run", &Value::Null, Some((&r, "s"))),
            secs(120)
        );
        assert!(l.extended(secs(120)));
        assert!(!l.extended(secs(10)));
        assert!(!ToolTimeouts::uniform(None).extended(secs(120)));
    }
    #[test]
    fn interactive_waits_have_their_own_deadlines() {
        for name in [
            "delegate_task",
            "manage_connections",
            "manage_catalog",
            "clarify",
            "set_theme",
            "setup_beat",
        ] {
            assert_eq!(
                ToolTimeouts::default().for_call(false, name, &Value::Null, None),
                None,
                "{name}"
            );
        }
        assert_eq!(
            ToolTimeouts::default().for_call(false, "read_file", &Value::Null, None),
            secs(420)
        );
    }
}
