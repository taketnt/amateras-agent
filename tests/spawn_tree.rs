#[path = "transfer/spawn.rs"]
pub mod spawn;
use amateras_agent::gateway::session_ancillary::subagent_records;
use serde_json::{json, Value};
use spawn::*;
fn ids(tree: &SpawnTree, start: u64) -> Vec<u64> {
    tree.ancestors(Instance(start))
        .map(|n| n.instance.0)
        .collect()
}
fn walk(mode: &str) {
    let mut nodes = chain(14);
    match mode {
        "missing" => nodes[11].parent = Some(Instance(61)),
        "root" => nodes[11].parent = None,
        "foreign" => nodes[10].store = "other".into(),
        "cycle" => nodes[11].parent = Some(Instance(14)),
        "inner_cycle" => nodes[11].parent = Some(Instance(13)),
        "equal_labels" => {
            for n in &mut nodes {
                n.session = "rebuilt".into()
            }
        }
        "reversed" => nodes.reverse(),
        "evicted" => nodes[11].fallback_route = Some("route".into()),
        "no_label" => nodes[11].session.clear(),
        _ => (),
    }
    let t = SpawnTree::new(Some(Instance(1)), nodes).unwrap();
    let expected = match mode {
        "missing" | "root" | "cycle" | "inner_cycle" | "foreign" => vec![13, 12],
        _ => vec![13, 12, 11, 10, 9, 8, 7, 6],
    };
    assert_eq!(ids(&t, 14), expected);
    assert_eq!(ids(&t, 2), [1]);
    assert!(ids(&t, 1).is_empty());
    assert!(ids(&t, 30).is_empty());
    assert_eq!(t.resident().unwrap().instance, Instance(1));
}
fn reject(mode: &str) {
    let mut n = chain(3);
    match mode {
        "duplicate" => n.push(node(2, None)),
        "zero" => n.push(node(0, None)),
        "self_parent" => n[2].parent = Some(Instance(3)),
        "null_parent" => n[2].parent = Some(Instance(0)),
        "no_store" => n[2].store.clear(),
        "blank_store" => n[1].store = " ".into(),
        "evicted_parent" => n[0].fallback_route = Some("route".into()),
        "missing_parent" => {
            n.remove(0);
        }
        "unnamed_parent" => n[0].session = " ".into(),
        _ => unreachable!(),
    }
    assert!(SpawnTree::new(Some(Instance(1)), n).is_err());
}
fn bind(mode: &str) {
    let mut t = SpawnTree::new(Some(Instance(1)), chain(4)).unwrap();
    t.bind("child", 7, Instance(2)).unwrap();
    let (id, generation, instance) = match mode {
        "zero_generation" => ("other", 0, 3),
        "empty" => ("", 1, 3),
        "spaces" => ("  ", 1, 3),
        "duplicate_id" => ("child", 7, 3),
        "replacement" => ("child", 8, 3),
        "duplicate_instance" => ("other", 8, 2),
        "unknown_instance" => ("other", 7, 40),
        "parent" => ("other", 7, 1),
        _ => unreachable!(),
    };
    assert!(t.bind(id, generation, Instance(instance)).is_err());
    assert_eq!(t.child("child", 7, "database"), Some(Instance(2)));
    assert_eq!(t.child("child", 8, "database"), None);
    assert_eq!(t.child("child", 7, "other"), None);
    assert_eq!(t.child("other", 7, "database"), None);
    t.bind("other", 8, Instance(3)).unwrap();
    assert_eq!(t.child("other", 8, "database"), Some(Instance(3)));
}
fn record(id: &str, owner: &str, parent: &str) -> Value {
    json!({"subagent_id":id,"owner_agent_session_id":owner,"parent_id":parent,"store_key":"db"})
}
fn legacy(mode: &str) {
    let mut rows = vec![
        record("worker", "none", "child"),
        record("child", "none", "parent"),
        record("parent", "root", ""),
    ];
    let mut roots = vec!["root".to_string()];
    let mut expected = vec!["worker", "child", "parent"];
    let mut store = "db";
    match mode {
        "forward" => {
            rows.reverse();
            expected.reverse()
        }
        "other_store" => {
            rows[1]["store_key"] = json!("foreign");
            expected = vec!["parent"]
        }
        "duplicate" => {
            rows.push(record("child", "other", ""));
            expected.clear()
        }
        "duplicate_foreign" => {
            let mut x = record("child", "other", "");
            x["store_key"] = json!("foreign");
            rows.push(x)
        }
        "blank" => {
            rows.push(record("", "root", ""));
            rows.push(record("other", "", ""));
            roots.push(String::new())
        }
        "missing_store" => {
            store = "";
            expected.clear()
        }
        "missing_root" => {
            roots.clear();
            expected.clear()
        }
        "unreachable_cycle" => rows.extend([record("a", "", "b"), record("b", "", "a")]),
        "reachable_cycle" => rows[2]["parent_id"] = json!("worker"),
        "malformed" => rows.extend([
            Value::Null,
            json!({"subagent_id":2,"store_key":"db","owner_agent_session_id":"root"}),
        ]),
        "multiple_roots" => {
            roots.push("prior".into());
            rows.push(record("older", "prior", ""));
            expected.push("older")
        }
        "reverse" => (),
        _ => unreachable!(),
    }
    let got = subagent_records(&rows, store, &roots);
    assert_eq!(
        got.iter()
            .map(|r| r["subagent_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        expected
    );
}
macro_rules! suite{
    ($f:ident,$($case:ident),*)=>{mod $f{$(#[test]fn $case(){super::$f(stringify!($case))})*}}
}
suite!(
    walk,
    missing,
    root,
    foreign,
    cycle,
    inner_cycle,
    equal_labels,
    reversed,
    evicted,
    no_label,
    limit
);
suite!(
    reject,
    duplicate,
    zero,
    self_parent,
    null_parent,
    no_store,
    blank_store,
    evicted_parent,
    missing_parent,
    unnamed_parent
);
suite!(
    bind,
    zero_generation,
    empty,
    spaces,
    duplicate_id,
    replacement,
    duplicate_instance,
    unknown_instance,
    parent
);
suite!(
    legacy,
    forward,
    other_store,
    duplicate,
    duplicate_foreign,
    blank,
    missing_store,
    missing_root,
    unreachable_cycle,
    reachable_cycle,
    malformed,
    multiple_roots,
    reverse
);
#[test]
fn long_reversed_chain() {
    let rows: Vec<_> = (1..=4096)
        .rev()
        .map(|i| {
            record(
                &i.to_string(),
                if i == 1 { "root" } else { "" },
                &(i - 1).to_string(),
            )
        })
        .collect();
    let found = subagent_records(&rows, "db", &["root".into()]);
    assert_eq!(found.len(), rows.len());
    assert_eq!(found[0]["subagent_id"], "4096");
    assert_eq!(found.last().unwrap()["subagent_id"], "1");
}
#[test]
fn absent_resident_after_eviction() {
    let mut tree = SpawnTree::new(None, chain(3)).unwrap();
    assert!(tree.resident().is_none());
    tree.bind("job", u64::MAX, Instance(3)).unwrap();
    assert_eq!(tree.child("job", u64::MAX, "database"), Some(Instance(3)));
    assert_eq!(ids(&tree, 3), [2, 1]);
}
