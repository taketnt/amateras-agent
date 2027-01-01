#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
fn edit(db: &mut Connection, op: &str, p: Value) -> Result<Value, PersistenceError> {
    mutate_runtime_session(
        db,
        4,
        "owner",
        &root(),
        "edit",
        0,
        &json!({"operation":op,"payload":p}),
        Some(0),
    )
}
const END: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const HEADER: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const DELIM: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
use amateras_agent::persistence::sqlite::conversation::_store::rewind::{
    plan_user_turn_rewind, rewind_user_turn,
};
fn sync(db: &Connection) {
    db.execute_batch("UPDATE sessions SET row_count=(SELECT count(*) FROM messages WHERE session_id=sessions.id)").unwrap()
}
fn ask(kind: &str) -> Value {
    match kind {
        "legacy" => {
            json!({"role":"user","display_kind":"hidden","_compressed_summary":true,"content":format!("summary{END} ask")})
        }
        "merged" => {
            json!({"role":"user","_compressed_summary":1,"content":format!("{HEADER} ask {DELIM}summary{END}")})
        }
        "steer" => json!({"role":"user","content":"ask","display_kind":"steer"}),
        "blocked" => {
            json!({"role":"user","content":amateras_agent::agent::turn_context::PRE_LLM_BLOCK_WITHHELD_PROMPT,"display_metadata":{"withheld_prompt":"ask"}})
        }
        _ => json!({"role":"user","content":"ask","display_identity":"private","display_order":33}),
    }
}
mod roundtrip {
    use super::*;
    fn check(kind: &str, before: usize, after: usize, route: &str) {
        let mut db = database();
        let sid = root();
        for _ in 0..before {
            append(&db, &sid, ask("plain"));
        }
        append(
            &db,
            &sid,
            json!({"role":"user","content":"inactive","active":0}),
        );
        let id = append(&db, &sid, ask(kind));
        for _ in 0..after {
            append(&db, &sid, json!({"role":"assistant","content":"reply"}));
        }
        sync(&db);
        let saved = rows(&db, &sid);
        let summary = matches!(kind, "legacy" | "merged");
        if route == "local" {
            let plan = plan_user_turn_rewind(&db, &sid, -1, true).unwrap();
            assert_eq!(plan.target(), id);
            assert_eq!(plan.content(), "ask");
            let r = rewind_user_turn(&mut db, plan).unwrap();
            assert_eq!(r.rewound_count, after + 1);
            assert_eq!(r.turns_undone, 1);
            assert_eq!(r.live_view["content"], "ask");
        } else {
            let payload = json!({"target_message_id":id});
            let first = edit(&mut db, "rewind", payload.clone()).unwrap();
            let result = &first["result"];
            assert_eq!(result["rewound_count"], after + 1);
            assert_eq!(result["execution_generation"], 1);
            let msg = &result["target_message"];
            assert_eq!(msg["id"], id);
            assert_eq!(msg["content"], "ask");
            for key in [
                "_row_id",
                "display_identity",
                "display_order",
                "display_metadata",
                "_compressed_summary",
            ] {
                assert!(msg.get(key).is_none())
            }
            let head = if summary {
                json!(saved.len() + 1)
            } else if before == 0 {
                Value::Null
            } else {
                json!(before)
            };
            assert_eq!(result["new_head_id"], head);
            assert_eq!(
                result["replacement_message_id"],
                if summary { head } else { Value::Null }
            );
            let replay = edit(&mut db, "rewind", payload).unwrap();
            assert_eq!(replay["replayed"], true);
            assert_eq!(&replay["result"], result);
        }
        let current = rows(&db, &sid);
        assert_eq!(current.len(), saved.len() + usize::from(summary));
        assert_eq!(current[..before + 1], saved[..before + 1]);
        for r in &current[before + 1..saved.len()] {
            assert_eq!(r["active"], 0);
            assert_eq!(r["compacted"], 0)
        }
        if summary {
            assert_eq!(current.last().unwrap()["content"], format!("summary{END}"));
            assert_eq!(current.last().unwrap()["display_kind"], "hidden")
        }
        let (count, rev, n, phase): (usize, i64, i64, String) = db
            .query_row(
                "SELECT row_count,revision,rewind_count,phase FROM sessions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((count, rev, n), (current.len(), 1, 1));
        assert_eq!(
            phase,
            if before == 0 && !summary {
                "new"
            } else {
                "complete"
            }
        );
    }
    #[test]
    fn roundtrip_plain_n0_n0_local() {
        check("plain", 0, 0, "local")
    }
    #[test]
    fn roundtrip_plain_n0_n0_runtime() {
        check("plain", 0, 0, "runtime")
    }
    #[test]
    fn roundtrip_plain_n0_n1_local() {
        check("plain", 0, 1, "local")
    }
    #[test]
    fn roundtrip_plain_n0_n1_runtime() {
        check("plain", 0, 1, "runtime")
    }
    #[test]
    fn roundtrip_plain_n0_n2_local() {
        check("plain", 0, 2, "local")
    }
    #[test]
    fn roundtrip_plain_n0_n2_runtime() {
        check("plain", 0, 2, "runtime")
    }
    #[test]
    fn roundtrip_plain_n1_n0_local() {
        check("plain", 1, 0, "local")
    }
    #[test]
    fn roundtrip_plain_n1_n0_runtime() {
        check("plain", 1, 0, "runtime")
    }
    #[test]
    fn roundtrip_plain_n1_n1_local() {
        check("plain", 1, 1, "local")
    }
    #[test]
    fn roundtrip_plain_n1_n1_runtime() {
        check("plain", 1, 1, "runtime")
    }
    #[test]
    fn roundtrip_plain_n1_n2_local() {
        check("plain", 1, 2, "local")
    }
    #[test]
    fn roundtrip_plain_n1_n2_runtime() {
        check("plain", 1, 2, "runtime")
    }
    #[test]
    fn roundtrip_plain_n2_n0_local() {
        check("plain", 2, 0, "local")
    }
    #[test]
    fn roundtrip_plain_n2_n0_runtime() {
        check("plain", 2, 0, "runtime")
    }
    #[test]
    fn roundtrip_plain_n2_n1_local() {
        check("plain", 2, 1, "local")
    }
    #[test]
    fn roundtrip_plain_n2_n1_runtime() {
        check("plain", 2, 1, "runtime")
    }
    #[test]
    fn roundtrip_plain_n2_n2_local() {
        check("plain", 2, 2, "local")
    }
    #[test]
    fn roundtrip_plain_n2_n2_runtime() {
        check("plain", 2, 2, "runtime")
    }
    #[test]
    fn roundtrip_steer_n0_n0_local() {
        check("steer", 0, 0, "local")
    }
    #[test]
    fn roundtrip_steer_n0_n0_runtime() {
        check("steer", 0, 0, "runtime")
    }
    #[test]
    fn roundtrip_steer_n0_n1_local() {
        check("steer", 0, 1, "local")
    }
    #[test]
    fn roundtrip_steer_n0_n1_runtime() {
        check("steer", 0, 1, "runtime")
    }
    #[test]
    fn roundtrip_steer_n0_n2_local() {
        check("steer", 0, 2, "local")
    }
    #[test]
    fn roundtrip_steer_n0_n2_runtime() {
        check("steer", 0, 2, "runtime")
    }
    #[test]
    fn roundtrip_steer_n1_n0_local() {
        check("steer", 1, 0, "local")
    }
    #[test]
    fn roundtrip_steer_n1_n0_runtime() {
        check("steer", 1, 0, "runtime")
    }
    #[test]
    fn roundtrip_steer_n1_n1_local() {
        check("steer", 1, 1, "local")
    }
    #[test]
    fn roundtrip_steer_n1_n1_runtime() {
        check("steer", 1, 1, "runtime")
    }
    #[test]
    fn roundtrip_steer_n1_n2_local() {
        check("steer", 1, 2, "local")
    }
    #[test]
    fn roundtrip_steer_n1_n2_runtime() {
        check("steer", 1, 2, "runtime")
    }
    #[test]
    fn roundtrip_steer_n2_n0_local() {
        check("steer", 2, 0, "local")
    }
    #[test]
    fn roundtrip_steer_n2_n0_runtime() {
        check("steer", 2, 0, "runtime")
    }
    #[test]
    fn roundtrip_steer_n2_n1_local() {
        check("steer", 2, 1, "local")
    }
    #[test]
    fn roundtrip_steer_n2_n1_runtime() {
        check("steer", 2, 1, "runtime")
    }
    #[test]
    fn roundtrip_steer_n2_n2_local() {
        check("steer", 2, 2, "local")
    }
    #[test]
    fn roundtrip_steer_n2_n2_runtime() {
        check("steer", 2, 2, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n0_n0_local() {
        check("blocked", 0, 0, "local")
    }
    #[test]
    fn roundtrip_blocked_n0_n0_runtime() {
        check("blocked", 0, 0, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n0_n1_local() {
        check("blocked", 0, 1, "local")
    }
    #[test]
    fn roundtrip_blocked_n0_n1_runtime() {
        check("blocked", 0, 1, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n0_n2_local() {
        check("blocked", 0, 2, "local")
    }
    #[test]
    fn roundtrip_blocked_n0_n2_runtime() {
        check("blocked", 0, 2, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n1_n0_local() {
        check("blocked", 1, 0, "local")
    }
    #[test]
    fn roundtrip_blocked_n1_n0_runtime() {
        check("blocked", 1, 0, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n1_n1_local() {
        check("blocked", 1, 1, "local")
    }
    #[test]
    fn roundtrip_blocked_n1_n1_runtime() {
        check("blocked", 1, 1, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n1_n2_local() {
        check("blocked", 1, 2, "local")
    }
    #[test]
    fn roundtrip_blocked_n1_n2_runtime() {
        check("blocked", 1, 2, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n2_n0_local() {
        check("blocked", 2, 0, "local")
    }
    #[test]
    fn roundtrip_blocked_n2_n0_runtime() {
        check("blocked", 2, 0, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n2_n1_local() {
        check("blocked", 2, 1, "local")
    }
    #[test]
    fn roundtrip_blocked_n2_n1_runtime() {
        check("blocked", 2, 1, "runtime")
    }
    #[test]
    fn roundtrip_blocked_n2_n2_local() {
        check("blocked", 2, 2, "local")
    }
    #[test]
    fn roundtrip_blocked_n2_n2_runtime() {
        check("blocked", 2, 2, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n0_n0_local() {
        check("legacy", 0, 0, "local")
    }
    #[test]
    fn roundtrip_legacy_n0_n0_runtime() {
        check("legacy", 0, 0, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n0_n1_local() {
        check("legacy", 0, 1, "local")
    }
    #[test]
    fn roundtrip_legacy_n0_n1_runtime() {
        check("legacy", 0, 1, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n0_n2_local() {
        check("legacy", 0, 2, "local")
    }
    #[test]
    fn roundtrip_legacy_n0_n2_runtime() {
        check("legacy", 0, 2, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n1_n0_local() {
        check("legacy", 1, 0, "local")
    }
    #[test]
    fn roundtrip_legacy_n1_n0_runtime() {
        check("legacy", 1, 0, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n1_n1_local() {
        check("legacy", 1, 1, "local")
    }
    #[test]
    fn roundtrip_legacy_n1_n1_runtime() {
        check("legacy", 1, 1, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n1_n2_local() {
        check("legacy", 1, 2, "local")
    }
    #[test]
    fn roundtrip_legacy_n1_n2_runtime() {
        check("legacy", 1, 2, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n2_n0_local() {
        check("legacy", 2, 0, "local")
    }
    #[test]
    fn roundtrip_legacy_n2_n0_runtime() {
        check("legacy", 2, 0, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n2_n1_local() {
        check("legacy", 2, 1, "local")
    }
    #[test]
    fn roundtrip_legacy_n2_n1_runtime() {
        check("legacy", 2, 1, "runtime")
    }
    #[test]
    fn roundtrip_legacy_n2_n2_local() {
        check("legacy", 2, 2, "local")
    }
    #[test]
    fn roundtrip_legacy_n2_n2_runtime() {
        check("legacy", 2, 2, "runtime")
    }
    #[test]
    fn roundtrip_merged_n0_n0_local() {
        check("merged", 0, 0, "local")
    }
    #[test]
    fn roundtrip_merged_n0_n0_runtime() {
        check("merged", 0, 0, "runtime")
    }
    #[test]
    fn roundtrip_merged_n0_n1_local() {
        check("merged", 0, 1, "local")
    }
    #[test]
    fn roundtrip_merged_n0_n1_runtime() {
        check("merged", 0, 1, "runtime")
    }
    #[test]
    fn roundtrip_merged_n0_n2_local() {
        check("merged", 0, 2, "local")
    }
    #[test]
    fn roundtrip_merged_n0_n2_runtime() {
        check("merged", 0, 2, "runtime")
    }
    #[test]
    fn roundtrip_merged_n1_n0_local() {
        check("merged", 1, 0, "local")
    }
    #[test]
    fn roundtrip_merged_n1_n0_runtime() {
        check("merged", 1, 0, "runtime")
    }
    #[test]
    fn roundtrip_merged_n1_n1_local() {
        check("merged", 1, 1, "local")
    }
    #[test]
    fn roundtrip_merged_n1_n1_runtime() {
        check("merged", 1, 1, "runtime")
    }
    #[test]
    fn roundtrip_merged_n1_n2_local() {
        check("merged", 1, 2, "local")
    }
    #[test]
    fn roundtrip_merged_n1_n2_runtime() {
        check("merged", 1, 2, "runtime")
    }
    #[test]
    fn roundtrip_merged_n2_n0_local() {
        check("merged", 2, 0, "local")
    }
    #[test]
    fn roundtrip_merged_n2_n0_runtime() {
        check("merged", 2, 0, "runtime")
    }
    #[test]
    fn roundtrip_merged_n2_n1_local() {
        check("merged", 2, 1, "local")
    }
    #[test]
    fn roundtrip_merged_n2_n1_runtime() {
        check("merged", 2, 1, "runtime")
    }
    #[test]
    fn roundtrip_merged_n2_n2_local() {
        check("merged", 2, 2, "local")
    }
    #[test]
    fn roundtrip_merged_n2_n2_runtime() {
        check("merged", 2, 2, "runtime")
    }
}
mod abort {
    use super::*;
    fn check(kind: &str, fault: &str) {
        let mut db = database();
        let sid = root();
        let id = append(&db, &sid, ask(kind));
        sync(&db);
        match fault {
            "admission" => admit(&db, &sid, "started", None),
            "archive" => db.execute_batch("UPDATE sessions SET archived=1").unwrap(),
            "offset" => db.execute_batch("UPDATE sessions SET row_count=0").unwrap(),
            _ => {
                let target = match fault {
                    "receipt" => "INSERT ON state_meta",
                    "message" => "UPDATE ON messages",
                    "generation" => "UPDATE OF runtime_generation ON sessions",
                    _ => "UPDATE OF runtime_revision ON sessions",
                };
                db.execute_batch(&format!(
                    "CREATE TRIGGER fault BEFORE {target} BEGIN SELECT RAISE(ABORT,'test'); END;"
                ))
                .unwrap()
            }
        }
        let original = rows(&db, &sid);
        assert!(edit(&mut db, "rewind", json!({"target_message_id":id})).is_err());
        assert_eq!(rows(&db, &sid), original);
        assert_eq!(
            db.query_row(
                "SELECT revision+runtime_revision+runtime_generation+rewind_count FROM sessions",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }
    #[test]
    fn abort_plain_receipt() {
        check("plain", "receipt")
    }
    #[test]
    fn abort_plain_generation() {
        check("plain", "generation")
    }
    #[test]
    fn abort_plain_revision() {
        check("plain", "revision")
    }
    #[test]
    fn abort_plain_message() {
        check("plain", "message")
    }
    #[test]
    fn abort_plain_admission() {
        check("plain", "admission")
    }
    #[test]
    fn abort_plain_archive() {
        check("plain", "archive")
    }
    #[test]
    fn abort_plain_offset() {
        check("plain", "offset")
    }
    #[test]
    fn abort_steer_receipt() {
        check("steer", "receipt")
    }
    #[test]
    fn abort_steer_generation() {
        check("steer", "generation")
    }
    #[test]
    fn abort_steer_revision() {
        check("steer", "revision")
    }
    #[test]
    fn abort_steer_message() {
        check("steer", "message")
    }
    #[test]
    fn abort_steer_admission() {
        check("steer", "admission")
    }
    #[test]
    fn abort_steer_archive() {
        check("steer", "archive")
    }
    #[test]
    fn abort_steer_offset() {
        check("steer", "offset")
    }
    #[test]
    fn abort_legacy_receipt() {
        check("legacy", "receipt")
    }
    #[test]
    fn abort_legacy_generation() {
        check("legacy", "generation")
    }
    #[test]
    fn abort_legacy_revision() {
        check("legacy", "revision")
    }
    #[test]
    fn abort_legacy_message() {
        check("legacy", "message")
    }
    #[test]
    fn abort_legacy_admission() {
        check("legacy", "admission")
    }
    #[test]
    fn abort_legacy_archive() {
        check("legacy", "archive")
    }
    #[test]
    fn abort_legacy_offset() {
        check("legacy", "offset")
    }
    #[test]
    fn abort_merged_receipt() {
        check("merged", "receipt")
    }
    #[test]
    fn abort_merged_generation() {
        check("merged", "generation")
    }
    #[test]
    fn abort_merged_revision() {
        check("merged", "revision")
    }
    #[test]
    fn abort_merged_message() {
        check("merged", "message")
    }
    #[test]
    fn abort_merged_admission() {
        check("merged", "admission")
    }
    #[test]
    fn abort_merged_archive() {
        check("merged", "archive")
    }
    #[test]
    fn abort_merged_offset() {
        check("merged", "offset")
    }
    #[test]
    fn abort_blocked_receipt() {
        check("blocked", "receipt")
    }
    #[test]
    fn abort_blocked_generation() {
        check("blocked", "generation")
    }
    #[test]
    fn abort_blocked_revision() {
        check("blocked", "revision")
    }
    #[test]
    fn abort_blocked_message() {
        check("blocked", "message")
    }
    #[test]
    fn abort_blocked_admission() {
        check("blocked", "admission")
    }
    #[test]
    fn abort_blocked_archive() {
        check("blocked", "archive")
    }
    #[test]
    fn abort_blocked_offset() {
        check("blocked", "offset")
    }
}
mod stale {
    use super::*;
    fn check(kind: &str, change: &str) {
        let mut db = database();
        let sid = root();
        append(&db, &sid, ask(kind));
        sync(&db);
        let plan = plan_user_turn_rewind(&db, &sid, 0, false).unwrap();
        match change {
            "content" => db
                .execute_batch("UPDATE messages SET body=json_set(body,'$.content','changed')")
                .unwrap(),
            "active" => db
                .execute_batch("UPDATE messages SET body=json_set(body,'$.active',0)")
                .unwrap(),
            "revision" => db.execute_batch("UPDATE sessions SET revision=1").unwrap(),
            _ => {
                append(&db, &sid, ask("plain"));
                sync(&db)
            }
        }
        let original = rows(&db, &sid);
        assert!(rewind_user_turn(&mut db, plan).is_err());
        assert_eq!(rows(&db, &sid), original)
    }
    #[test]
    fn stale_plain_content() {
        check("plain", "content")
    }
    #[test]
    fn stale_plain_active() {
        check("plain", "active")
    }
    #[test]
    fn stale_plain_revision() {
        check("plain", "revision")
    }
    #[test]
    fn stale_plain_append() {
        check("plain", "append")
    }
    #[test]
    fn stale_steer_content() {
        check("steer", "content")
    }
    #[test]
    fn stale_steer_active() {
        check("steer", "active")
    }
    #[test]
    fn stale_steer_revision() {
        check("steer", "revision")
    }
    #[test]
    fn stale_steer_append() {
        check("steer", "append")
    }
    #[test]
    fn stale_legacy_content() {
        check("legacy", "content")
    }
    #[test]
    fn stale_legacy_active() {
        check("legacy", "active")
    }
    #[test]
    fn stale_legacy_revision() {
        check("legacy", "revision")
    }
    #[test]
    fn stale_legacy_append() {
        check("legacy", "append")
    }
    #[test]
    fn stale_merged_content() {
        check("merged", "content")
    }
    #[test]
    fn stale_merged_active() {
        check("merged", "active")
    }
    #[test]
    fn stale_merged_revision() {
        check("merged", "revision")
    }
    #[test]
    fn stale_merged_append() {
        check("merged", "append")
    }
    #[test]
    fn stale_blocked_content() {
        check("blocked", "content")
    }
    #[test]
    fn stale_blocked_active() {
        check("blocked", "active")
    }
    #[test]
    fn stale_blocked_revision() {
        check("blocked", "revision")
    }
    #[test]
    fn stale_blocked_append() {
        check("blocked", "append")
    }
}

#[test]
fn extreme_ordinal_does_not_select_first() {
    let db = database();
    append(&db, &root(), ask("plain"));
    for n in [isize::MIN, -2, 1, isize::MAX] {
        assert!(plan_user_turn_rewind(&db, &root(), n, false).is_err())
    }
}
#[test]
fn retire_only_linked_steers() {
    for kind in ["plain", "steer"] {
        let mut db = database();
        append(
            &db,
            &root(),
            json!({"role":"user","content":"ask","active":0,"compacted":1,"display_kind":"steer","display_order":2}),
        );
        let id = append(&db, &root(), ask(kind));
        sync(&db);
        edit(&mut db, "rewind", json!({"target_message_id":id})).unwrap();
        assert_eq!(
            rows(&db, &root())[0]["compacted"],
            i32::from(kind == "plain")
        );
    }
}
