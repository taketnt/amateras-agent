#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/jobs.rs"]
pub mod jobs;
#[path = "transfer/reset.rs"]
pub mod reset;
#[path = "transfer/spawn.rs"]
pub mod spawn;
use client::actor;
use fixture::*;
use jobs::*;
use spawn::*;

fn resident(id: u64) -> SpawnNode {
    let mut r = node(id, None);
    r.session = "live".into();
    r
}
fn setup(depth: usize, mode: &str) -> Work {
    let key = reset::route();
    let mut w = Work::new(
        depth,
        vec![
            row("proc_1234", "worker", &key, false),
            row("proc_2222", &root(), "unrelated", false),
        ],
        "",
    );
    let mut current = resident(1);
    let mut old = resident(2);
    let mut agent = node(3, Some(1));
    let mut worker = child("worker", "unknown");
    let mut nodes = vec![];
    let mut parent = child("parent", "unknown");
    let mut orchestrator = node(4, Some(2));
    match mode {
        "direct" => (),
        "nested" => {
            agent.parent = Some(Instance(4));
            orchestrator.parent = Some(Instance(1))
        }
        "intermediate" => {
            agent.parent = Some(Instance(5));
            nodes.push(node(5, Some(1)))
        }
        "prior" => {
            agent.parent = Some(Instance(2));
            worker["owner_agent_session_id"] = json!(root())
        }
        "durable_parent" => {
            agent.parent = Some(Instance(4));
            parent["owner_agent_session_id"] = json!(root())
        }
        "current_label" => {
            worker["owner_agent_session_id"] = json!(w.owner.target);
            agent.parent = Some(Instance(2))
        }
        "fallback" | "other_route" | "other_session" | "old_store" => {
            old.session = if mode == "other_session" {
                "foreign".into()
            } else {
                root()
            };
            old.fallback_route = Some(if mode == "other_route" {
                "different".into()
            } else {
                key
            });
            if mode == "old_store" {
                old.store = "other".into()
            }
            agent.parent = Some(Instance(2))
        }
        "fake_parent" => {
            agent.parent = Some(Instance(2));
            worker["parent_id"] = json!("parent");
            orchestrator.parent = Some(Instance(1))
        }
        "same_label" => {
            agent.parent = Some(Instance(2));
            worker["owner_agent_session_id"] = json!("live")
        }
        "foreign_row" => worker["store_key"] = json!("other"),
        "foreign_node" => agent.store = "other".into(),
        "foreign_hop" => {
            let mut hop = node(5, Some(1));
            hop.store = "other".into();
            nodes.push(hop);
            agent.parent = Some(Instance(5))
        }
        "expired" => agent.parent = Some(Instance(99)),
        "orphan" => agent.parent = None,
        "cycle" => {
            agent.parent = Some(Instance(4));
            orchestrator.parent = Some(Instance(3))
        }
        "stale" => worker["generation"] = json!(11),
        "missing_generation" => worker["generation"] = Value::Null,
        "string_generation" => worker["generation"] = json!("12"),
        "unbound" => worker["owner_agent_session_id"] = json!(w.owner.target),
        "wrong_store" => current.store = "other".into(),
        "wrong_parent" => current.session = "next".into(),
        "duplicate" => w.owner.records.push(worker.clone()),
        "absent" => (),
        _ => panic!("unexpected mode {mode}"),
    }
    nodes.extend([current, old, agent, orchestrator]);
    let mut tree = SpawnTree::new((mode != "absent").then_some(Instance(1)), nodes).unwrap();
    if mode != "unbound" {
        tree.bind("worker", 12, Instance(3)).unwrap()
    }
    tree.bind("parent", 12, Instance(4)).unwrap();
    w.owner.tree = Some(tree);
    w.owner.bytes = b"private transcript".to_vec();
    w.owner.records.extend([worker, parent]);
    w
}
fn check(mode: &str, m: &str, depth: usize) {
    let mut w = setup(depth, mode);
    let body = match m {
        "subagent.steer" => json!({"subagent_id":"worker","text":"go"}),
        "subagent.interrupt" | "subagent.tail" => json!({"subagent_id":"worker"}),
        "process.kill" => json!({"process_id":"proc_1234"}),
        _ => json!({}),
    };
    let r = w.send(m, body);
    let can_control = matches!(mode, "direct" | "nested" | "intermediate");
    let visible = can_control
        || matches!(
            mode,
            "prior" | "current_label" | "durable_parent" | "fallback"
        );
    if matches!(
        mode,
        "wrong_store" | "wrong_parent" | "duplicate" | "absent"
    ) {
        assert_eq!(r["error"]["message"], "stale_generation", "{m} {r}");
        assert!(w.owner.events.is_empty() && w.log.borrow().is_empty());
        return;
    }
    let result = &r["result"];
    if m != "process.kill" || can_control {
        assert!(result.is_object(), "{m} {r}")
    }
    match m {
        "subagent.list" => {
            let rows = result["subagents"].as_array().unwrap();
            let ids: Vec<_> = rows
                .iter()
                .map(|row| row["subagent_id"].as_str().unwrap())
                .collect();
            let mut expected = vec![];
            if visible {
                expected.push("worker")
            }
            if matches!(
                mode,
                "nested" | "durable_parent" | "fake_parent" | "fallback"
            ) {
                expected.push("parent")
            }
            assert_eq!(ids, expected, "{r}");
            for key in [
                "store_key",
                "fallback_route",
                "instance",
                "generation",
                "sensitive",
                "owner_agent_session_id",
            ] {
                assert!(!r.to_string().contains(key), "{r}")
            }
        }
        "subagent.tail" => {
            assert_eq!(result["available"], can_control);
            assert_eq!(
                result["text"],
                if can_control {
                    "private transcript"
                } else {
                    ""
                }
            );
            if can_control {
                assert_eq!(w.owner.events, ["open:worker"])
            }
        }
        "subagent.steer" => {
            assert_eq!(
                result["status"],
                if can_control { "queued" } else { "rejected" }
            );
            if can_control {
                assert_eq!(w.owner.events, ["steer:worker:go"])
            }
        }
        "subagent.interrupt" => {
            assert_eq!(result["found"], can_control);
            assert_eq!(
                w.owner.events,
                if can_control {
                    ["interrupt:worker"]
                } else {
                    ["pending:worker"]
                }
            )
        }
        "process.list" => {
            let rows = result["processes"].as_array().unwrap();
            assert_eq!(rows.len(), usize::from(can_control));
            if can_control {
                assert_eq!(rows[0]["session_id"], "proc_1234")
            }
        }
        "process.kill" => {
            if can_control {
                assert_eq!(result["status"], "killed")
            } else {
                assert_eq!(r["error"]["message"], "process_not_found")
            }
        }
        "process.stop" => {
            assert_eq!(
                result,
                &json!({"killed":usize::from(can_control),"delegations":3})
            );
            assert_eq!(w.owner.events, ["stop"])
        }
        _ => unreachable!(),
    }
    if can_control && matches!(m, "process.stop" | "process.kill") {
        assert_eq!(*w.log.borrow(), ["proc_1234"])
    } else {
        assert!(w.log.borrow().is_empty())
    }
    if !can_control && !matches!(m, "subagent.interrupt" | "process.stop") {
        assert!(w.owner.events.is_empty())
    }
}
macro_rules! scenarios{
    ($($name:ident),*)=>{$(mod $name{
        #[test]fn list(){super::check(stringify!($name),"subagent.list",0)}
        #[test]fn compressed(){super::check(stringify!($name),"subagent.list",3)}
        #[test]fn steer(){super::check(stringify!($name),"subagent.steer",1)}
        #[test]fn interrupt(){super::check(stringify!($name),"subagent.interrupt",0)}
        #[test]fn transcript(){super::check(stringify!($name),"subagent.tail",2)}
        #[test]fn processes(){super::check(stringify!($name),"process.list",3)}
        #[test]fn kill(){super::check(stringify!($name),"process.kill",1)}
        #[test]fn stop(){super::check(stringify!($name),"process.stop",0)}
    })*}
}
scenarios!(
    direct,
    nested,
    intermediate,
    prior,
    durable_parent,
    current_label,
    fallback,
    other_route,
    other_session,
    old_store,
    fake_parent,
    same_label,
    foreign_row,
    foreign_node,
    foreign_hop,
    expired,
    orphan,
    cycle,
    stale,
    missing_generation,
    string_generation,
    unbound,
    wrong_store,
    wrong_parent,
    duplicate,
    absent
);

fn detached(mode: &str) {
    let mut w = setup(2, mode);
    let mut tree = SpawnTree::new(None, [node(3, None)]).unwrap();
    tree.bind("worker", 12, Instance(3)).unwrap();
    w.owner.tree = Some(tree);
    let mut jobs = w.scope();
    jobs.agent_session = None;
    let a = actor(&["read", "control"]);
    let p = json!({"session_id":root()});
    let rows = jobs.dispatch(&a, "subagent.list", &p).unwrap();
    assert_eq!(
        rows["subagents"].as_array().unwrap().len(),
        usize::from(mode == "prior")
    );
    let child = json!({"session_id":root(),"subagent_id":"worker"});
    assert_eq!(
        jobs.dispatch(&a, "subagent.interrupt", &child).unwrap()["found"],
        false
    );
    assert_eq!(
        jobs.dispatch(&a, "subagent.tail", &child).unwrap()["available"],
        false
    );
    assert!(w.owner.events.is_empty());
}
#[test]
fn no_resident_with_history() {
    detached("prior")
}
#[test]
fn no_resident_or_history() {
    detached("direct")
}

fn pending(mode: &'static str) {
    let mut w = setup(1, "direct");
    w.owner.records.clear();
    w.owner.result = mode;
    w.owner.after_pending = Some(|owner| {
        if owner.result == "lost" {
            owner.tree = None;
            return;
        }
        let id = if matches!(owner.result, "replace" | "recorded") {
            7
        } else {
            1
        };
        let parent = if owner.result == "orphan" { 99 } else { id };
        let mut tree =
            SpawnTree::new(Some(Instance(id)), [resident(id), node(8, Some(parent))]).unwrap();
        tree.bind(
            "late",
            if owner.result == "stale" { 13 } else { 12 },
            Instance(8),
        )
        .unwrap();
        owner.tree = Some(tree);
        owner.records.push(child("late", &owner.target));
    });
    let r = w.send("subagent.interrupt", json!({"subagent_id":"late"}));
    match mode {
        "replace" | "recorded" | "lost" => {
            assert_eq!(r["error"]["message"], "stale_generation", "{r}")
        }
        "stale" | "orphan" => assert_eq!(r["result"]["found"], false, "{r}"),
        _ => {
            assert_eq!(r["result"]["found"], true, "{r}");
            assert_eq!(w.owner.events, ["pending:late", "interrupt:late"]);
            return;
        }
    }
    assert_eq!(w.owner.events, ["pending:late"])
}
#[test]
fn same_session_new_parent() {
    pending("replace")
}
#[test]
fn recorded_before_rebuild() {
    pending("recorded")
}
#[test]
fn lost_snapshot_during_wait() {
    pending("lost")
}
#[test]
fn late_child_under_dead_parent() {
    pending("orphan")
}
#[test]
fn stale_generation_during_wait() {
    pending("stale")
}
#[test]
fn attached_during_wait() {
    pending("attached")
}
#[test]
fn attached_during_storage_failure() {
    pending("storage")
}
