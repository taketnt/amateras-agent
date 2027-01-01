#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/jobs.rs"]
pub mod jobs;
#[path = "transfer/reset.rs"]
pub mod reset;
use fixture::*;
use jobs::*;
fn check(depth: usize, case: &'static str) {
    let k = reset::route();
    let tip = if depth == 0 {
        root()
    } else {
        format!("tip{}", depth - 1)
    };
    let mut rows = vec![
        row("proc_1111", &root(), &k, false),
        row("proc_11110", "foreign", &k, false),
        row("proc_2222", &root(), "another", false),
        row("proc_3333", "worker", &k, false),
        row("proc_4444", &tip, &k, true),
        row("proc_5555", "live", &k, false),
        row("proc_6666", "disowned", &k, false),
        row("proc_7777", &root(), &root(), false),
    ];
    rows[3].owner.task_id.clear();
    if case == "limits" {
        rows[0].command = "界".repeat(230);
        rows[0].output = format!("old{}終", "字".repeat(32767));
    }
    let deny = match case {
        "deny_list" => "list",
        "deny_kill" => "kill",
        "partial" => "proc_3333",
        "save_error" => "save",
        _ => "",
    };
    let mut w = Work::new(depth, rows, deny);
    let mut worker = child("worker", "parent");
    worker["parent_id"] = json!("parent");
    let mut other = child("disowned", &tip);
    other["store_key"] = json!("other");
    w.owner.records = vec![worker, other, child("parent", &tip)];
    match case {
        "list" | "limits" | "sandbox" | "deny_list" | "stale" | "unbound" => {
            if case == "sandbox" {
                w.caller.sandbox_key = "wrong".into()
            }
            if case == "stale" {
                w.owner.target = "another".into()
            }
            if case == "unbound" {
                w.owner.route = "elsewhere".into()
            }
            let r = w.send("process.list", json!({}));
            match case {
                "stale" | "unbound" => assert_eq!(r["error"]["message"], "stale_generation", "{r}"),
                "deny_list" => assert_eq!(r["error"]["message"], "permission_denied", "{r}"),
                "sandbox" => assert_eq!(r["result"]["processes"], json!([]), "{r}"),
                _ => {
                    let v = r["result"]["processes"]
                        .as_array()
                        .unwrap_or_else(|| panic!("{r}"));
                    assert_eq!(
                        v.iter()
                            .map(|r| r["session_id"].as_str().unwrap())
                            .collect::<Vec<_>>(),
                        [
                            "proc_1111",
                            "proc_3333",
                            "proc_4444",
                            "proc_5555",
                            "proc_7777"
                        ]
                    );
                    assert_eq!(v[2]["exit_code"], 2);
                    assert_eq!(v[2]["completion_reason"], "done");
                    assert_eq!(v[2]["started_epoch"], 5);
                    assert!(!r.to_string().contains("secret"));
                    if case == "limits" {
                        assert_eq!(v[0]["command"], "界".repeat(200));
                        assert_eq!(v[0]["output_tail"], format!("{}終", "字".repeat(32767)));
                    }
                }
            }
            assert!(w.log.borrow().is_empty());
        }
        "stop" | "partial" | "deny_kill" | "bulk_stale" => {
            if case == "bulk_stale" {
                w.owner.target = "moved".into()
            }
            let r = w.send("process.stop", json!({}));
            if case == "bulk_stale" {
                assert_eq!(r["error"]["message"], "stale_generation", "{r}");
                assert!(w.owner.events.is_empty());
                assert!(w.log.borrow().is_empty());
                return;
            }
            let mut wanted = vec!["proc_1111", "proc_3333", "proc_5555", "proc_7777"];
            if case == "partial" {
                wanted.remove(1);
            }
            if case == "deny_kill" {
                wanted.clear()
            }
            assert_eq!(
                r["result"],
                json!({"killed":wanted.len(),"delegations":3}),
                "{r}"
            );
            assert_eq!(w.owner.events, ["stop"]);
            assert_eq!(*w.log.borrow(), wanted)
        }
        _ => {
            let id = match case {
                "single" => "proc_1111",
                "exited" | "save_error" => "proc_4444",
                "child_task" => "proc_3333",
                "parent" => "proc_7777",
                "agent" => "proc_5555",
                "wrong_key" => "proc_2222",
                "wrong_task" => "proc_11110",
                "wrong_store" => "proc_6666",
                "prefix" => "proc_111",
                "suffix" => "1111",
                "space" => "proc_1111 ",
                _ => "proc_ffff",
            };
            let r = w.send("process.kill", json!({"process_id":id}));
            match case {
                "single" | "child_task" | "parent" | "agent" => {
                    assert_eq!(r["result"]["status"], "killed", "{r}");
                    assert_eq!(r["result"]["session_id"], id);
                    assert_eq!(r["result"]["output"], "***");
                    assert_eq!(*w.log.borrow(), [id])
                }
                "exited" => {
                    assert_eq!(r["result"]["status"], "already_exited", "{r}");
                    assert_eq!(r["result"]["exit_code"], 2);
                    assert_eq!(*w.log.borrow(), ["saved:proc_4444"])
                }
                "save_error" => assert_eq!(r["error"]["message"], "storage_unavailable", "{r}"),
                _ => {
                    assert_eq!(r["error"]["message"], "process_not_found", "{r}");
                    assert!(w.log.borrow().is_empty())
                }
            }
            assert!(w.owner.events.is_empty())
        }
    }
}
macro_rules! scenarios {
    ($($name:ident),*)=>{$(
        mod $name {
            #[test]fn original(){super::check(0,stringify!($name))}
            #[test]fn rotated(){super::check(1,stringify!($name))}
            #[test]fn twice(){super::check(2,stringify!($name))}
            #[test]fn chain(){super::check(5,stringify!($name))}
            #[test]fn long_chain(){super::check(10,stringify!($name))}
        }
    )*}
}
scenarios!(
    list,
    limits,
    sandbox,
    deny_list,
    stale,
    unbound,
    stop,
    partial,
    deny_kill,
    bulk_stale,
    single,
    exited,
    save_error,
    child_task,
    parent,
    agent,
    wrong_key,
    wrong_task,
    wrong_store,
    prefix,
    suffix,
    space,
    missing
);
