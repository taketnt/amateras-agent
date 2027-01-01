#[path = "transfer/branches.rs"]
mod fixture;
use fixture::*;

fn branch(last: Value, mode: &str, explicit: bool, completed: bool, visible: bool) {
    let mut db = database();
    let sid = root();
    let first = append(&db, &sid, json!({"role":"assistant","content":"前"}));
    let id = append(&db, &sid, last);
    append(&db, &sid, json!({"role":"user","content":"後"}));
    let (live, eligible) = match mode {
        "idle" => (false, visible),
        "queued" => {
            admit(&db, &sid, "queued", None);
            (false, visible)
        }
        "started" => {
            admit(&db, &sid, "started", Some(first));
            (true, false)
        }
        "fresh" => {
            admit(&db, &sid, "started", Some(0));
            (true, false)
        }
        "claimed" => {
            admit(&db, &sid, "started", Some(id));
            (true, visible)
        }
        "lease" => {
            db.execute(
                "INSERT INTO session_turn_leases VALUES(?,'worker',1,9e12)",
                [&sid],
            )
            .unwrap();
            (true, completed)
        }
        "worker" => {
            db.execute("INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest) VALUES('id',?,'child',4,1,'running','hash')",[&sid]).unwrap();
            (true, completed)
        }
        _ => panic!(),
    };
    let result = fork(&mut db, explicit.then_some(id));
    if explicit && !eligible {
        let error = result.unwrap_err();
        assert_eq!(
            error.refusal_reason(),
            Some(if visible {
                "session_busy"
            } else {
                "invalid_params"
            })
        );
        return;
    }
    let rows = result.unwrap();
    if mode == "fresh" {
        assert!(rows.is_empty());
        return;
    }
    assert_eq!(rows[0]["content"], "前");
    let tail = !live && !explicit;
    assert_eq!(rows.len(), 1 + usize::from(eligible) + usize::from(tail));
    if tail {
        assert_eq!(rows.last().unwrap()["content"], "後");
    }
}
macro_rules! case {
    ($test:ident,$mode:literal,$explicit:literal) => {
        #[test]
        fn $test() {
            run($mode, $explicit)
        }
    };
}
macro_rules! matrix {
    ($group:ident,$row:expr,$completed:literal,$visible:literal) => {
        mod $group {
            use super::*;
            fn run(mode: &str, explicit: bool) {
                branch($row, mode, explicit, $completed, $visible)
            }
            case!(idle, "idle", false);
            case!(idle_explicit, "idle", true);
            case!(queued, "queued", false);
            case!(queued_explicit, "queued", true);
            case!(started, "started", false);
            case!(started_explicit, "started", true);
            case!(claimed, "claimed", false);
            case!(claimed_explicit, "claimed", true);
            case!(lease, "lease", false);
            case!(lease_explicit, "lease", true);
            case!(worker, "worker", false);
            case!(worker_explicit, "worker", true);
        }
    };
}
matrix!(user, json!({"role":"user"}), false, true);
matrix!(assistant, json!({"role":"assistant"}), true, true);
matrix!(tool, json!({"role":"tool"}), false, true);
matrix!(system, json!({"role":"system"}), false, true);
matrix!(
    hidden,
    json!({"role":"assistant","display_kind":"hidden"}),
    false,
    true
);
matrix!(
    posted,
    json!({"role":"assistant","display_kind":"message"}),
    true,
    true
);
matrix!(
    summary,
    json!({"role":"user","display_kind":"hidden","_compressed_summary":true}),
    true,
    true
);
matrix!(
    visible_summary,
    json!({"role":"user","_compressed_summary":true}),
    false,
    true
);
matrix!(
    hidden_user,
    json!({"role":"user","display_kind":"hidden"}),
    false,
    true
);
matrix!(
    calls,
    json!({"role":"assistant","tool_calls":[{"id":"c"}]}),
    false,
    true
);
matrix!(
    serialized,
    json!({"role":"assistant","tool_calls":"[{}]"}),
    false,
    true
);
matrix!(
    empty,
    json!({"role":"assistant","tool_calls":[]}),
    true,
    true
);
matrix!(
    empty_json,
    json!({"role":"assistant","tool_calls":"[]"}),
    true,
    true
);
matrix!(
    empty_text,
    json!({"role":"assistant","tool_calls":""}),
    true,
    true
);
matrix!(
    archived,
    json!({"role":"assistant","active":0,"compacted":1}),
    false,
    false
);
matrix!(
    deleted,
    json!({"role":"assistant","active":false}),
    false,
    false
);
matrix!(
    incomplete,
    json!({"role":"assistant","finish_reason":"incomplete"}),
    false,
    true
);
matrix!(
    verification_required,
    json!({"role":"assistant","finish_reason":"verification_required"}),
    false,
    true
);
matrix!(
    background_completion_pending,
    json!({"role":"assistant","finish_reason":"background_completion_pending"}),
    false,
    true
);
matrix!(
    verify_hook_continue,
    json!({"role":"assistant","finish_reason":"verify_hook_continue"}),
    false,
    true
);
matrix!(
    kanban_terminal_required,
    json!({"role":"assistant","finish_reason":"kanban_terminal_required"}),
    false,
    true
);
matrix!(
    stop,
    json!({"role":"assistant","finish_reason":"stop"}),
    true,
    true
);
matrix!(
    length,
    json!({"role":"assistant","finish_reason":"length"}),
    true,
    true
);
#[test]
fn first_turn_without_compression() {
    branch(json!({"role":"assistant"}), "fresh", false, true, true)
}
#[test]
fn first_turn_reply_selected() {
    branch(json!({"role":"assistant"}), "fresh", true, true, true)
}
