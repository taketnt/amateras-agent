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
    let mut w = Work::new(depth, vec![], "");
    let t = w.owner.target.clone();
    let mut nested = child("child", "unrelated");
    nested["parent_id"] = json!("parent");
    let mut foreign = child("hidden", &t);
    foreign["store_key"] = json!("other");
    let mut queued = child("queued", "live");
    queued["status"] = json!("queued");
    queued["accepting_steer"] = json!(false);
    let mut corrupt = child("invalid", &t);
    corrupt["started_at"] = json!("yesterday");
    w.owner.records = vec![
        nested,
        foreign,
        child("parent", &t),
        child("old", &root()),
        queued,
        corrupt,
        child("foreign", "unrelated"),
    ];
    w.owner.result = case;
    match case {
        "roster" | "storage" | "duplicate" | "same_id_other_store" => {
            if case == "duplicate" {
                w.owner.records.push(child("parent", "unrelated"))
            }
            if case == "same_id_other_store" {
                w.owner.records[1]["subagent_id"] = json!("parent")
            }
            let r = w.send("subagent.list", json!({}));
            if case == "duplicate" {
                assert_eq!(r["error"]["message"], "stale_generation", "{r}");
                return;
            }
            let v = &r["result"];
            let rows = v["subagents"].as_array().unwrap_or_else(|| panic!("{r}"));
            assert_eq!(
                rows.iter()
                    .map(|r| r["subagent_id"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                ["child", "parent", "old", "queued", "invalid"]
            );
            assert_eq!(rows[0]["child_session_id"], "private-child");
            assert_eq!(rows[0]["started_at"], 4);
            assert!(rows[3]["started_at"].is_null() && rows[4]["started_at"].is_null());
            assert!(!r.to_string().contains("sensitive") && !r.to_string().contains("store_key"));
            if case == "storage" {
                assert_eq!(v["delegations"], json!([]));
                assert_eq!(v["outcomes"], json!([]))
            } else {
                assert_eq!(v["delegations"][0]["delegation_id"], "one");
                assert_eq!(v["outcomes"].as_array().unwrap().len(), depth + 1);
                assert_eq!(v["outcomes"][0]["delegation_id"], root());
                assert_eq!(v["outcomes"][depth]["delegation_id"], t);
            }
            assert!(w.owner.events.is_empty())
        }
        "tail" | "boundary" | "broken" | "split" | "missing" | "hidden" | "foreign" | "empty"
        | "ancestor" => {
            let id = match case {
                "hidden" | "foreign" => case,
                "ancestor" => "old",
                _ => "child",
            };
            let (bytes, expected) = match case {
                "boundary" => (vec![97; 16384], "a".repeat(16384)),
                "split" => (
                    format!("頭{}", "x".repeat(16383)).into_bytes(),
                    "x".repeat(16383),
                ),
                "broken" => (vec![0xff, 97, 0xe2, 0x80, 98, 0xc2], "ab".into()),
                "empty" => (vec![], String::new()),
                _ => ("日本語".as_bytes().to_vec(), "日本語".into()),
            };
            w.owner.bytes = bytes;
            let r = w.send("subagent.tail", json!({"subagent_id":id}));
            let accessible =
                !matches!(case, "foreign" | "hidden") && (case != "ancestor" || depth == 0);
            let available = accessible && case != "missing";
            assert_eq!(
                r["result"],
                json!({"subagent_id":id,"available":available,"text":if available{expected}else{String::new()},"truncated":case=="split"}),
                "{r}"
            );
            assert_eq!(w.owner.events.len(), usize::from(accessible))
        }
        "steer" | "closed" | "queued" | "unknown" | "hidden_steer" | "old_steer" => {
            let id = match case {
                "queued" | "unknown" => case,
                "hidden_steer" => "hidden",
                "old_steer" => "old",
                _ => "child",
            };
            let r = w.send(
                "subagent.steer",
                json!({"subagent_id":id,"text":"  続行  "}),
            );
            let sent = matches!(case, "steer" | "closed") || (case == "old_steer" && depth == 0);
            assert_eq!(
                r["result"],
                json!({"subagent_id":id,"status":if sent&&case!="closed"{"queued"}else{"rejected"},"text":"  続行  "}),
                "{r}"
            );
            if sent {
                assert_eq!(w.owner.events, [format!("steer:{id}:  続行  ")])
            } else {
                assert!(w.owner.events.is_empty())
            }
        }
        _ => {
            let id = match case {
                "interrupt" => "child",
                "other_store" => "hidden",
                "queued_stop" => "queued",
                _ => "late",
            };
            if case == "pending_error" {
                w.owner.result = "storage"
            }
            let r = w.send("subagent.interrupt", json!({"subagent_id":id}));
            match case {
                "changed" => assert_eq!(r["error"]["message"], "stale_generation", "{r}"),
                "pending_error" => assert_eq!(r["error"]["message"], "storage_unavailable", "{r}"),
                _ => assert_eq!(
                    r["result"],
                    json!({"found":!matches!(case,"absent"|"other_store"),"subagent_id":id}),
                    "{r}"
                ),
            }
            match case {
                "interrupt" | "queued_stop" => {
                    assert_eq!(w.owner.events, [format!("interrupt:{id}")])
                }
                "race" | "race_error" => {
                    assert_eq!(w.owner.events, ["pending:late", "interrupt:late"])
                }
                _ => assert_eq!(w.owner.events, [format!("pending:{id}")]),
            }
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
    roster,
    storage,
    duplicate,
    same_id_other_store,
    tail,
    boundary,
    broken,
    split,
    missing,
    hidden,
    foreign,
    empty,
    ancestor,
    steer,
    closed,
    queued,
    unknown,
    hidden_steer,
    old_steer,
    interrupt,
    other_store,
    queued_stop,
    pending_error,
    changed,
    absent,
    race,
    race_error,
    recorded
);
