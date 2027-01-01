//! A live child can transfer up to three running processes to its direct parent.
use super::process_registry_access::Caller;
use crate::terminal_backends::process_registry::{
    Operation, ProcessHost, ProcessRegistry, RegistryResult,
};
use serde_json::{json, Value};
pub const MAX_HANDOFFS_PER_CHILD: usize = 3;
#[derive(Clone)]
pub struct Parent {
    pub owner: Caller,
    pub container_task_id: String,
    /// Host-provided lifetime identifier, unique even when a child task id is reused.
    pub child_generation: String,
}
pub fn handoff_process<H: ProcessHost>(
    registry: &mut ProcessRegistry<H>,
    caller: &Caller,
    session_id: &str,
    args: &Value,
) -> RegistryResult<Value> {
    let note = args["data"]
        .as_str()
        .map(|s| s.trim_matches(crate::utils::text::whitespace))
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .ok_or("a handoff note is required")?;
    if caller.task_id.is_empty() {
        return Err("handoff requires a live child");
    }
    let parent = registry.host.live_parent(caller).ok_or("no live parent")?;
    if parent.owner.sandbox_key != caller.sandbox_key
        || parent.owner.task_id.trim().is_empty()
        || parent.owner.task_id == caller.task_id
        || parent.child_generation.is_empty()
        || parent.container_task_id.is_empty()
    {
        return Err("invalid parent identity");
    }
    let key = (
        caller.sandbox_key.clone(),
        caller.task_id.clone(),
        parent.child_generation.clone(),
    );
    let count = registry.handoffs.get(&key).copied().unwrap_or_default();
    if count >= MAX_HANDOFFS_PER_CHILD {
        return Err("handoff cap reached");
    }
    let id = registry.resolve(caller, session_id)?;
    let current = &registry.rows[&id];
    if current.exit.is_some() || current.owner.task_id != caller.task_id {
        return Err("not a running process owned by this child");
    }
    registry.host.authorize(
        caller,
        Operation::Handoff {
            key: &current.key,
            parent: &parent,
            note,
        },
    )?;
    let mut row = current.clone();
    row.owner = parent.owner;
    row.task_id = parent.container_task_id;
    row.handoff_note = Some(registry.host.redact(note));
    row.notify_on_complete = true;
    registry
        .host
        .commit_handoff(caller, &parent.child_generation, count, &row)?;
    let result = json!({"status":"handed_off","session_id":id,"command":row.command,"note":"The parent now owns this process and receives its completion."});
    registry.handoffs.insert(key, count + 1);
    registry.wait_policy.forget(&id);
    registry.rows.insert(id, row);
    Ok(result)
}

crate::native::inputs::fields! {
    Args {
        data || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        agent,
    }
}

crate::native::inputs::normalized! {
    Args {
        data_strip ["data"] trim true true => "",
    }
}

#[cfg(test)]
mod tool_path_tests {
    use super::*;
    use crate::terminal_backends::process_registry::{Checkpoint, ProcessKey, Start, Update};
    use crate::tools::process_registry_stdin::InputKind;
    use std::time::Duration;
    fn caller(task: &str) -> Caller {
        Caller {
            task_id: task.into(),
            session_key: format!("session-{task}"),
            sandbox_key: "sandbox".into(),
        }
    }
    struct Local {
        next: usize,
        fail: bool,
    }
    impl ProcessHost for Local {
        fn authorize(&mut self, _: &Caller, _: Operation<'_>) -> RegistryResult<()> {
            Ok(())
        }
        fn redact(&self, s: &str) -> String {
            s.to_owned()
        }
        fn now(&self) -> u64 {
            1
        }
        fn max_wait(&self) -> Duration {
            Duration::ZERO
        }
        fn spawn(
            &mut self,
            _: &Caller,
            _: &Start<'_>,
        ) -> RegistryResult<(ProcessKey, String, InputKind)> {
            let id = ["proc_abcd", "proc_abcdef", "proc_12345", "proc_98765"][self.next].to_owned();
            self.next += 1;
            Ok((
                ProcessKey {
                    id,
                    pid: None,
                    generation: 1,
                },
                "shared".into(),
                InputKind::Detached,
            ))
        }
        fn save(&mut self, _: &Checkpoint) -> RegistryResult<()> {
            Ok(())
        }
        fn recover(&mut self, _: &Caller) -> RegistryResult<Vec<Checkpoint>> {
            unreachable!()
        }
        fn update(&mut self, _: &ProcessKey, _: Duration) -> RegistryResult<Update> {
            unreachable!()
        }
        fn write(&mut self, _: &ProcessKey, _: &[u8]) -> RegistryResult<usize> {
            unreachable!()
        }
        fn close(&mut self, _: &ProcessKey, _: u8) -> RegistryResult<()> {
            unreachable!()
        }
        fn kill(&mut self, _: &ProcessKey) -> RegistryResult<()> {
            unreachable!()
        }
        fn live_parent(&self, _: &Caller) -> Option<Parent> {
            Some(Parent {
                owner: caller("parent"),
                container_task_id: "container".into(),
                child_generation: "one".into(),
            })
        }
        fn commit_handoff(
            &mut self,
            _: &Caller,
            _: &str,
            _: usize,
            row: &Checkpoint,
        ) -> RegistryResult<()> {
            if self.fail {
                return Err("save failed");
            }
            assert_eq!(row.handoff_note.as_deref(), Some("watch"));
            assert!(row.notify_on_complete);
            Ok(())
        }
    }
    fn registry() -> ProcessRegistry<Local> {
        let mut r = ProcessRegistry::new(
            Local {
                next: 0,
                fail: false,
            },
            &Value::Null,
        );
        for _ in 0..4 {
            r.spawn(
                &caller("child"),
                Start {
                    command: "test",
                    cwd: None,
                    pty: false,
                    notify_on_complete: false,
                },
            )
            .unwrap();
        }
        r
    }
    #[test]
    fn exact_id_precedes_prefix() {
        let r = registry();
        let child = caller("child");
        assert!(r.resolve(&child, "abcd").is_err());
        assert_eq!(r.resolve(&child, "proc_abcd").unwrap(), "proc_abcd");
        assert_eq!(r.resolve(&child, "abcde").unwrap(), "proc_abcdef");
        for other in [
            caller("shared"),
            Caller {
                sandbox_key: "other".into(),
                ..child.clone()
            },
        ] {
            assert_eq!(r.resolve(&other, "proc_abcd"), Err("not_found"));
        }
    }
    #[test]
    fn commit_before_transfer() {
        let mut r = registry();
        let child = caller("child");
        let data = json!({"data":"watch"});
        r.host.fail = true;
        assert_eq!(
            handoff_process(&mut r, &child, "1234", &data),
            Err("save failed")
        );
        assert!(r.handoffs.is_empty());
        assert_eq!(r.rows["proc_12345"].owner, child);
        r.host.fail = false;
        assert!(handoff_process(&mut r, &child, "1234", &json!({"data":"\u{1f}"})).is_err());
        for id in ["1234", "9876", "abcde"] {
            let v = handoff_process(&mut r, &child, id, &data).unwrap();
            assert_eq!(v["status"], "handed_off");
            assert!(r.resolve(&child, id).is_err());
            assert!(r.resolve(&caller("parent"), id).is_ok());
        }
        assert_eq!(
            handoff_process(&mut r, &child, "proc_abcd", &data),
            Err("handoff cap reached")
        );
    }
}
