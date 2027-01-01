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

fn chain() -> Connection {
    let db = database();
    db.execute(
        "UPDATE sessions SET end_reason='compression',ended_at=1",
        [],
    )
    .unwrap();
    for (id, key) in [
        ("tip", None),
        ("fork", Some("_forked_from")),
        ("branch", Some("_branched_from")),
        ("delegate", Some("_delegate_from")),
        ("reset", Some("_reset_from")),
    ] {
        let config = key.map(|k| json!({k:root()}).to_string());
        db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,parent_session_id,model_config,started_at) VALUES(?,0,'new',0,'{}','acp',?,?,2)",params![id,root(),config]).unwrap();
    }
    db.execute("UPDATE state_meta SET value=json_set(value,'$.lineage',json_array(?1,'tip'),'$.entry.session_id','tip') WHERE key=?2",params![root(),format!("{POLICY_PREFIX}{}",root())]).unwrap();
    db
}
fn rev(db: &Connection, id: &str) -> i64 {
    db.query_row(
        "SELECT runtime_revision FROM sessions WHERE id=?",
        [id],
        |r| r.get(0),
    )
    .unwrap()
}
fn flags_case(flags: [Option<bool>; 4], membership: &str) {
    let mut db = chain();
    let mut p = json!({});
    for (k, flag) in ["archived", "hidden", "pinned", "unread"]
        .into_iter()
        .zip(flags)
    {
        if let Some(v) = flag {
            p[k] = json!(v)
        }
    }
    let project = match membership {
        "assigned" => {
            p["project_membership"] = json!({"state":"assigned","project_id":"active"});
            Some("active")
        }
        "detached" => {
            p["project_membership"] = json!({"state":"detached"});
            Some("")
        }
        "auto" => {
            p["project_membership"] = json!({"state":"auto"});
            None
        }
        _ => None,
    };
    if p == json!({}) {
        assert!(edit(&mut db, "sidebar", p).is_err());
        return;
    }
    let r = edit(&mut db, "sidebar", p.clone()).unwrap();
    assert_eq!(r["result"]["revision"], 1);
    for (key, value) in p.as_object().unwrap() {
        assert_eq!(&r["result"][key], value)
    }
    for id in [root().as_str(), "tip"] {
        assert_eq!(rev(&db, id), 1);
        let (archive, hidden, pinned, last, proj): (bool, bool, bool, Option<f64>, Option<String>) =
            db.query_row(
                "SELECT archived,hidden,pinned,last_read_at,project_id FROM sessions WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            [archive, hidden, pinned],
            flags[..3]
                .iter()
                .map(|v| v.unwrap_or(false))
                .collect::<Vec<_>>()
                .as_slice()
        );
        assert_eq!(last.map(|v| v == 0.), flags[3]);
        assert_eq!(proj.as_deref(), project);
    }
    for id in ["fork", "branch", "delegate", "reset"] {
        assert_eq!(rev(&db, id), 0)
    }
    if flags[0] == Some(true) {
        assert_eq!(r["gone"]["reason"], "archive");
        assert_eq!(r["gone"]["session_ids"].as_array().unwrap().len(), 2)
    } else {
        assert!(r["gone"].is_null())
    }
    let retry = edit(&mut db, "sidebar", p).unwrap();
    assert_eq!(retry["replayed"], true);
    assert!(retry["gone"].is_null());
    assert_eq!(retry["result"], r["result"]);
}
macro_rules! flags {
    ($name:ident,$a:expr,$h:expr,$p:expr,$u:expr) => {
        mod $name {
            fn run(state: &str) {
                super::flags_case([$a, $h, $p, $u], state)
            }
            #[test]
            fn assigned() {
                run("assigned")
            }
            #[test]
            fn detached() {
                run("detached")
            }
            #[test]
            fn auto() {
                run("auto")
            }
            #[test]
            fn unchanged() {
                run("unchanged")
            }
        }
    };
}
// Order is archive, hide, pin, unread.
flags!(omit_omit_omit_omit, None, None, None, None);
flags!(yes_omit_omit_omit, Some(true), None, None, None);
flags!(no_omit_omit_omit, Some(false), None, None, None);
flags!(omit_yes_omit_omit, None, Some(true), None, None);
flags!(yes_yes_omit_omit, Some(true), Some(true), None, None);
flags!(no_yes_omit_omit, Some(false), Some(true), None, None);
flags!(omit_no_omit_omit, None, Some(false), None, None);
flags!(yes_no_omit_omit, Some(true), Some(false), None, None);
flags!(no_no_omit_omit, Some(false), Some(false), None, None);
flags!(omit_omit_yes_omit, None, None, Some(true), None);
flags!(yes_omit_yes_omit, Some(true), None, Some(true), None);
flags!(no_omit_yes_omit, Some(false), None, Some(true), None);
flags!(omit_yes_yes_omit, None, Some(true), Some(true), None);
flags!(yes_yes_yes_omit, Some(true), Some(true), Some(true), None);
flags!(no_yes_yes_omit, Some(false), Some(true), Some(true), None);
flags!(omit_no_yes_omit, None, Some(false), Some(true), None);
flags!(yes_no_yes_omit, Some(true), Some(false), Some(true), None);
flags!(no_no_yes_omit, Some(false), Some(false), Some(true), None);
flags!(omit_omit_no_omit, None, None, Some(false), None);
flags!(yes_omit_no_omit, Some(true), None, Some(false), None);
flags!(no_omit_no_omit, Some(false), None, Some(false), None);
flags!(omit_yes_no_omit, None, Some(true), Some(false), None);
flags!(yes_yes_no_omit, Some(true), Some(true), Some(false), None);
flags!(no_yes_no_omit, Some(false), Some(true), Some(false), None);
flags!(omit_no_no_omit, None, Some(false), Some(false), None);
flags!(yes_no_no_omit, Some(true), Some(false), Some(false), None);
flags!(no_no_no_omit, Some(false), Some(false), Some(false), None);
flags!(omit_omit_omit_yes, None, None, None, Some(true));
flags!(yes_omit_omit_yes, Some(true), None, None, Some(true));
flags!(no_omit_omit_yes, Some(false), None, None, Some(true));
flags!(omit_yes_omit_yes, None, Some(true), None, Some(true));
flags!(yes_yes_omit_yes, Some(true), Some(true), None, Some(true));
flags!(no_yes_omit_yes, Some(false), Some(true), None, Some(true));
flags!(omit_no_omit_yes, None, Some(false), None, Some(true));
flags!(yes_no_omit_yes, Some(true), Some(false), None, Some(true));
flags!(no_no_omit_yes, Some(false), Some(false), None, Some(true));
flags!(omit_omit_yes_yes, None, None, Some(true), Some(true));
flags!(yes_omit_yes_yes, Some(true), None, Some(true), Some(true));
flags!(no_omit_yes_yes, Some(false), None, Some(true), Some(true));
flags!(omit_yes_yes_yes, None, Some(true), Some(true), Some(true));
flags!(
    yes_yes_yes_yes,
    Some(true),
    Some(true),
    Some(true),
    Some(true)
);
flags!(
    no_yes_yes_yes,
    Some(false),
    Some(true),
    Some(true),
    Some(true)
);
flags!(omit_no_yes_yes, None, Some(false), Some(true), Some(true));
flags!(
    yes_no_yes_yes,
    Some(true),
    Some(false),
    Some(true),
    Some(true)
);
flags!(
    no_no_yes_yes,
    Some(false),
    Some(false),
    Some(true),
    Some(true)
);
flags!(omit_omit_no_yes, None, None, Some(false), Some(true));
flags!(yes_omit_no_yes, Some(true), None, Some(false), Some(true));
flags!(no_omit_no_yes, Some(false), None, Some(false), Some(true));
flags!(omit_yes_no_yes, None, Some(true), Some(false), Some(true));
flags!(
    yes_yes_no_yes,
    Some(true),
    Some(true),
    Some(false),
    Some(true)
);
flags!(
    no_yes_no_yes,
    Some(false),
    Some(true),
    Some(false),
    Some(true)
);
flags!(omit_no_no_yes, None, Some(false), Some(false), Some(true));
flags!(
    yes_no_no_yes,
    Some(true),
    Some(false),
    Some(false),
    Some(true)
);
flags!(
    no_no_no_yes,
    Some(false),
    Some(false),
    Some(false),
    Some(true)
);
flags!(omit_omit_omit_no, None, None, None, Some(false));
flags!(yes_omit_omit_no, Some(true), None, None, Some(false));
flags!(no_omit_omit_no, Some(false), None, None, Some(false));
flags!(omit_yes_omit_no, None, Some(true), None, Some(false));
flags!(yes_yes_omit_no, Some(true), Some(true), None, Some(false));
flags!(no_yes_omit_no, Some(false), Some(true), None, Some(false));
flags!(omit_no_omit_no, None, Some(false), None, Some(false));
flags!(yes_no_omit_no, Some(true), Some(false), None, Some(false));
flags!(no_no_omit_no, Some(false), Some(false), None, Some(false));
flags!(omit_omit_yes_no, None, None, Some(true), Some(false));
flags!(yes_omit_yes_no, Some(true), None, Some(true), Some(false));
flags!(no_omit_yes_no, Some(false), None, Some(true), Some(false));
flags!(omit_yes_yes_no, None, Some(true), Some(true), Some(false));
flags!(
    yes_yes_yes_no,
    Some(true),
    Some(true),
    Some(true),
    Some(false)
);
flags!(
    no_yes_yes_no,
    Some(false),
    Some(true),
    Some(true),
    Some(false)
);
flags!(omit_no_yes_no, None, Some(false), Some(true), Some(false));
flags!(
    yes_no_yes_no,
    Some(true),
    Some(false),
    Some(true),
    Some(false)
);
flags!(
    no_no_yes_no,
    Some(false),
    Some(false),
    Some(true),
    Some(false)
);
flags!(omit_omit_no_no, None, None, Some(false), Some(false));
flags!(yes_omit_no_no, Some(true), None, Some(false), Some(false));
flags!(no_omit_no_no, Some(false), None, Some(false), Some(false));
flags!(omit_yes_no_no, None, Some(true), Some(false), Some(false));
flags!(
    yes_yes_no_no,
    Some(true),
    Some(true),
    Some(false),
    Some(false)
);
flags!(
    no_yes_no_no,
    Some(false),
    Some(true),
    Some(false),
    Some(false)
);
flags!(omit_no_no_no, None, Some(false), Some(false), Some(false));
flags!(
    yes_no_no_no,
    Some(true),
    Some(false),
    Some(false),
    Some(false)
);
flags!(
    no_no_no_no,
    Some(false),
    Some(false),
    Some(false),
    Some(false)
);
#[test]
fn clear_fallback_title() {
    let mut db = chain();
    db.execute("UPDATE sessions SET title='tip' WHERE id='tip'", [])
        .unwrap();
    let r = edit(&mut db, "rename", json!({"title":"  "})).unwrap();
    assert!(r["result"]["title"].is_null());
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sessions WHERE title IS NOT NULL",
            [],
            |r| r.get::<_, usize>(0)
        )
        .unwrap(),
        0
    );
}
#[test]
fn stale_tab_rename_blocks_older_tip_write() {
    let mut db = chain();
    let r = edit(&mut db, "rename", json!({"title":" 新しい  名前 "})).unwrap();
    assert_eq!(r["result"]["title"], "新しい 名前");
    assert_eq!(rev(&db, "tip"), 1);
    let err = mutate_runtime_session(
        &mut db,
        4,
        "owner",
        "tip",
        "stale",
        0,
        &json!({"operation":"rename","payload":{"title":"wrong"}}),
        None,
    )
    .unwrap_err();
    assert_eq!(err.refusal_reason(), Some("revision_conflict"));
}
#[test]
fn intentional_archive_releases_bot_name() {
    let mut db = database();
    db.execute_batch("UPDATE sessions SET title='Bot Chat',title_source='user',hidden=1,end_reason='agent_close'").unwrap();
    edit(&mut db, "archive", json!({"archived":true})).unwrap();
    assert!(db.query_row("SELECT archived=1 AND hidden=0 AND title IS NULL AND title_source IS NULL AND end_reason IS NULL FROM sessions",[],|r|r.get::<_,bool>(0)).unwrap());
}
#[test]
fn conflict_rolls_back_all_flags() {
    let mut db = chain();
    db.execute_batch("UPDATE sessions SET title='taken' WHERE id='fork'")
        .unwrap();
    assert!(edit(
        &mut db,
        "sidebar",
        json!({"title":"taken","archived":true,"pinned":true})
    )
    .is_err());
    assert_eq!(
        db.query_row(
            "SELECT sum(archived+pinned+runtime_revision) FROM sessions",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    )
}
#[test]
fn title_stolen_from_empty_ended_session_invalidates_old_revision() {
    let mut db = chain();
    db.execute_batch("INSERT INTO sessions(id,revision,phase,row_count,todos,title,ended_at) VALUES('ghost',0,'new',0,'{}','empty',1)").unwrap();
    edit(&mut db, "rename", json!({"title":"empty"})).unwrap();
    assert_eq!(rev(&db, "ghost"), 1);
}
#[test]
fn voice_titles_are_derived_without_overwriting_an_existing_title() {
    for (old, taken, expected) in [
        (true, false, "kept"),
        (false, false, "voice"),
        (false, true, "voice #2"),
    ] {
        let mut db = chain();
        db.execute(
            "UPDATE sessions SET title=?,model_config=json_object('keep',7) WHERE id='tip'",
            [old.then_some("kept")],
        )
        .unwrap();
        if taken {
            db.execute_batch("UPDATE sessions SET title='voice' WHERE id='fork'")
                .unwrap()
        }
        let reply = edit(
            &mut db,
            "rename",
            json!({"title":"voice","voice_chat":true}),
        )
        .unwrap();
        assert_eq!(reply["result"]["title"], expected);
        let (voice,keep,source):(bool,i64,Option<String>)=db.query_row("SELECT json_extract(model_config,'$._voice_chat'),json_extract(model_config,'$.keep'),title_source FROM sessions WHERE id='tip'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert!(voice);
        assert_eq!(keep, 7);
        assert_eq!(source.as_deref(), (!old).then_some("derived"));
    }
}

mod continuation {
    use super::*;
    use amateras_agent::persistence::authority::runtime::COMPACTED_TARGET_DETAIL;
    #[test]
    fn stale_policy_cannot_mutate_a_new_tip() {
        let mut db = chain();
        db.execute("UPDATE state_meta SET value=json_remove(json_set(value,'$.entry.session_id',?1),'$.lineage') WHERE key=?2",params![root(),format!("{POLICY_PREFIX}{}",root())]).unwrap();
        let err = edit(&mut db, "sidebar", json!({"pinned":true})).unwrap_err();
        assert_eq!(err.refusal_reason(), Some("storage_unavailable"));
        assert_eq!(rev(&db, "tip"), 0);
        assert_eq!(rev(&db, &root()), 0);
    }
    #[test]
    fn historical_target_is_compacted_only_for_a_visible_user_ancestor() {
        for id in [root().as_str(), "fork", "branch", "delegate", "reset"] {
            for (active, compacted, role) in [
                (1, 0, "user"),
                (0, 1, "user"),
                (0, 0, "user"),
                (1, 0, "assistant"),
            ] {
                let mut db = chain();
                let rid = append(
                    &db,
                    id,
                    json!({"role":role,"content":"past","active":active,"compacted":compacted}),
                );
                let err = edit(&mut db, "rewind", json!({"target_message_id":rid})).unwrap_err();
                let PersistenceError::AuthorityRefusal(err) = err else {
                    panic!("{err:?}")
                };
                assert_eq!(err.field.as_deref(), Some("target_message_id"), "{err:?}");
                assert_eq!(
                    err.detail.as_deref() == Some(COMPACTED_TARGET_DETAIL),
                    id == root() && role == "user" && (active == 1 || compacted == 1)
                );
                assert_eq!(rev(&db, id), 0)
            }
        }
    }
    #[test]
    fn rewind_replaces_only_the_physical_tip_and_advances_logical_generation() {
        let mut db = chain();
        let ancestor = json!({"role":"user","content":"past"});
        append(&db, &root(), ancestor.clone());
        let rid = append(&db, "tip", json!({"role":"user","content":"ask"}));
        db.execute_batch("UPDATE sessions SET row_count=1 WHERE id='tip'")
            .unwrap();
        let r = edit(&mut db, "rewind", json!({"target_message_id":rid})).unwrap();
        assert_eq!(rows(&db, &root()), [ancestor]);
        assert_eq!(rows(&db, "tip")[0]["active"], 0);
        assert_eq!(r["result"]["execution_generation"], 1);
        assert_eq!(rev(&db, "tip"), 1);
        assert_eq!(rev(&db, &root()), 1);
        assert_eq!(rev(&db, "branch"), 0);
    }
    #[test]
    fn explicit_preservation_requires_real_composite() {
        for row in [
            json!({"role":"user","content":"plain"}),
            json!({"role":"user","content":"summary","_compressed_summary":true}),
            json!({"role":"user","content":"notice","display_kind":"hidden"}),
        ] {
            let mut db = chain();
            let rid = append(&db, "tip", row.clone());
            db.execute_batch("UPDATE sessions SET row_count=1 WHERE id='tip'")
                .unwrap();
            let err = edit(
                &mut db,
                "rewind",
                json!({"target_message_id":rid,"preserve_compaction_handoff":true}),
            )
            .unwrap_err();
            assert_eq!(err.refusal_reason(), Some("invalid_params"));
            assert_eq!(rows(&db, "tip"), [row]);
        }
    }
    #[test]
    fn sibling_tip_keeps_its_flags() {
        let mut db = chain();
        db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,parent_session_id) VALUES('sibling',0,'new',0,'{}','acp',?)",[root()]).unwrap();
        mutate_runtime_session(
            &mut db,
            4,
            "owner",
            "tip",
            "hide",
            0,
            &json!({"operation":"sidebar","payload":{"hidden":true}}),
            None,
        )
        .unwrap();
        assert_eq!(rev(&db, "sibling"), 0);
        assert_eq!(rev(&db, "tip"), 1);
        assert_eq!(rev(&db, &root()), 1)
    }
}
