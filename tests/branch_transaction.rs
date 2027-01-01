#[path = "transfer/branches.rs"]
mod fixture;
use fixture::*;

fn count(db: &Connection, table: &str) -> i64 {
    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}
fn receipt(db: &Connection, sid: &str) -> Value {
    let raw: String = db
        .query_row(
            "SELECT value FROM state_meta WHERE key=?",
            [format!("{POLICY_PREFIX}{sid}")],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&raw).unwrap()
}
fn save(db: &Connection, record: &Value) {
    db.execute(
        "UPDATE state_meta SET value=? WHERE key=?",
        params![record.to_string(), format!("{POLICY_PREFIX}{}", root())],
    )
    .unwrap();
}
fn check_clean(db: &Connection) {
    assert!(db.is_autocommit());
    assert_eq!(count(db, "sessions"), 1);
    assert_eq!(count(db, "gateway_routing"), 0);
    assert_eq!(count(db, "state_meta"), 1);
    let rev: i64 = db
        .query_row("SELECT runtime_revision FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rev, 0);
}
fn commit(db: &mut Connection, payload: Value) -> Result<Value, PersistenceError> {
    mutate_runtime_session(
        db,
        4,
        "owner",
        &root(),
        "fork",
        0,
        &json!({"operation":"branch","payload":payload}),
        Some(0),
    )
}
#[test]
fn child_metadata() {
    let mut db = database();
    append(
        &db,
        &root(),
        json!({"role":"user","display_order":400,"id":88,"session_id":"old","timestamp":42,"message_uid":"u","display_metadata":{"answer":"ok"}}),
    );
    let r = commit(&mut db, json!({})).unwrap();
    assert_eq!(r["result"]["revision"], 1);
    assert_eq!(r["result"]["execution_generation"], 0);
    let child = r["result"]["branched_session_id"].as_str().unwrap();
    let record = receipt(&db, child);
    assert_eq!(record["policy"]["edit_approval_policy"], "ask");
    assert_eq!(record["principal_id"], "owner");
    assert_eq!(record["profile_id"], "work");
    assert_eq!(record["entry"]["origin"]["profile"], "work");
    assert_eq!(record["entry"]["origin"]["chat_id"], child);
    assert_eq!(record["route"], format!("local:work:{child}"));
    assert_eq!(record["picks"], json!(["reasoning", "workspace"]));
    assert_eq!(
        receipt(&db, &root())["policy"]["edit_approval_policy"],
        "auto"
    );
    let row = &rows(&db, child)[0];
    for key in ["id", "session_id", "display_order", "_row_id"] {
        assert!(row.get(key).is_none())
    }
    assert_eq!(row["message_uid"], "u");
    assert_eq!(row["timestamp"], 42);
    assert_eq!(row["display_metadata"]["answer"], "ok");
    let ok:bool=db.query_row("SELECT row_count=1 AND phase='complete' AND title='親 #2' AND title_source='derived' AND system_prompt_hash='hash' AND parent_session_id=?2 AND json_extract(model_config,'$._branched_from')=?2 AND json_extract(model_config,'$._fork_after_row_id')=(SELECT max(rowid) FROM messages WHERE session_id=?1) FROM sessions WHERE id=?1",params![child,root()],|r|r.get(0)).unwrap();
    assert!(ok);
}
#[test]
fn retry_after_new_turn() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    let r = commit(&mut db, json!({"title":"子"})).unwrap();
    admit(&db, &root(), "unknown", None);
    let replay = commit(&mut db, json!({"title":"子"})).unwrap();
    assert_eq!(replay["result"], r["result"]);
    assert_eq!(replay["replayed"], true);
    assert!(commit(&mut db, json!({"title":"別"})).is_err());
    assert_eq!(count(&db, "sessions"), 2);
    assert_eq!(count(&db, "gateway_routing"), 1);
}
#[test]
fn two_active_marks() {
    let mut db = database();
    let sid = root();
    let head = append(&db, &sid, json!({"role":"user"}));
    let tail = append(&db, &sid, json!({"role":"assistant"}));
    admit(&db, &sid, "started", Some(tail));
    admit(&db, &sid, "started", Some(head));
    assert_eq!(fork(&mut db, None).unwrap().len(), 1);
}
#[test]
fn unknown_admission() {
    let mut db = database();
    admit(&db, &root(), "unknown", None);
    assert_eq!(
        fork(&mut db, None).unwrap_err().refusal_reason(),
        Some("unknown_execution")
    );
    check_clean(&db)
}
#[test]
fn unknown_worker() {
    let mut db = database();
    db.execute("INSERT INTO worker_executions(execution_id,session_id,kind,owner_epoch,generation,status,adoption_digest) VALUES('x',?,'child',4,1,'unknown','hash')",[root()]).unwrap();
    assert_eq!(
        fork(&mut db, None).unwrap_err().refusal_reason(),
        Some("unknown_execution")
    );
    check_clean(&db)
}
#[test]
fn compression_locked() {
    let mut db = database();
    db.execute(
        "INSERT INTO compression_locks VALUES(?,'x',1,9e12)",
        [root()],
    )
    .unwrap();
    assert_eq!(
        fork(&mut db, None).unwrap_err().refusal_reason(),
        Some("session_busy")
    );
    check_clean(&db)
}
#[test]
fn expired_lease() {
    let mut db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute(
        "INSERT INTO session_turn_leases VALUES(?,'x',0,1)",
        [root()],
    )
    .unwrap();
    assert_eq!(fork(&mut db, None).unwrap().len(), 1);
}
#[test]
fn wrong_session_row() {
    let mut db = database();
    db.execute(
        "INSERT INTO sessions(id,revision,phase,row_count,todos) VALUES('other',0,'new',0,'{}')",
        [],
    )
    .unwrap();
    let id = append(&db, "other", json!({"role":"user"}));
    assert_eq!(
        fork(&mut db, Some(id)).unwrap_err().refusal_reason(),
        Some("invalid_params")
    );
    assert_eq!(count(&db, "sessions"), 2);
}
#[test]
fn archived_without_join() {
    let mut db = database();
    let i = append(
        &db,
        &root(),
        json!({"role":"assistant","active":0,"compacted":1}),
    );
    assert!(fork(&mut db, Some(i)).is_err());
    check_clean(&db)
}
fn joined(db: &Connection) -> [i64; 3] {
    let a = append(
        db,
        &root(),
        json!({"role":"assistant","active":0,"compacted":1,"message_uid":"a","content":"A","reasoning":"detail"}),
    );
    let b = append(
        db,
        &root(),
        json!({"role":"assistant","active":0,"compacted":1,"message_uid":"b","content":"B"}),
    );
    let j = append(
        db,
        &root(),
        json!({"role":"assistant","message_uid":"a","content":"A\nB","absorbed_message_uids":["b"],"display_metadata":{"model_only":true}}),
    );
    [a, b, j]
}
#[test]
fn repaired_full() {
    let mut db = database();
    let _ids = joined(&db);

    let result = fork(&mut db, None);
    let rows = result.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["content"], "A");
    assert_eq!(rows[0]["reasoning"], "detail");
    for r in rows {
        assert_eq!(r["active"], 1);
        assert_eq!(r["compacted"], 0);
    }
}
#[test]
fn repaired_first() {
    let mut db = database();
    let ids = joined(&db);

    let result = fork(&mut db, Some(ids[0]));
    let rows = result.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["content"], "A");
    assert_eq!(rows[0]["reasoning"], "detail");
    for r in rows {
        assert_eq!(r["active"], 1);
        assert_eq!(r["compacted"], 0);
    }
}
#[test]
fn repaired_second() {
    let mut db = database();
    let ids = joined(&db);

    let result = fork(&mut db, Some(ids[1]));
    let rows = result.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["content"], "A");
    assert_eq!(rows[0]["reasoning"], "detail");
    for r in rows {
        assert_eq!(r["active"], 1);
        assert_eq!(r["compacted"], 0);
    }
}
#[test]
fn repaired_join() {
    let mut db = database();
    let ids = joined(&db);

    let result = fork(&mut db, Some(ids[2]));
    let rows = result.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["content"], "A");
    assert_eq!(rows[0]["reasoning"], "detail");
    for r in rows {
        assert_eq!(r["active"], 1);
        assert_eq!(r["compacted"], 0);
    }
}
#[test]
fn repaired_claimed() {
    let mut db = database();
    let ids = joined(&db);
    admit(&db, &root(), "started", Some(ids[0]));
    let result = fork(&mut db, None);
    let rows = result.unwrap();
    // The mark names an archived row. With no earlier active rows the
    // completed join is the first available post-compaction boundary.
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["content"], "B");
    assert_eq!(rows[0]["content"], "A");
    assert_eq!(rows[0]["reasoning"], "detail");
    for r in rows {
        assert_eq!(r["active"], 1);
        assert_eq!(r["compacted"], 0);
    }
}
#[test]
fn repaired_beyond() {
    let mut db = database();
    // An active row below the mark disables the mid-turn compaction fallback.
    append(&db, &root(), json!({"role":"user","content":"original"}));
    let ids = joined(&db);
    admit(&db, &root(), "started", Some(ids[0]));
    let result = fork(&mut db, Some(ids[1]));
    assert_eq!(result.unwrap_err().refusal_reason(), Some("session_busy"));
    check_clean(&db);
}
#[test]
fn unrelated_archive() {
    let mut db = database();
    let ids = joined(&db);
    db.execute(
        "UPDATE messages SET body=json_set(body,'$.content','unrelated') WHERE rowid=?",
        [ids[1]],
    )
    .unwrap();
    let r = fork(&mut db, None).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["content"], "A\nB");
}

fn compressed(in_place: bool, lease: bool, choose: &str) {
    let mut db = database();
    let sid = root();
    let old = append(&db, &sid, json!({"role":"user","compacted":1,"active":0}));
    let target = if in_place {
        sid.as_str()
    } else {
        db.execute(
            "UPDATE sessions SET end_reason='compression',ended_at=1",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO sessions(id,revision,phase,row_count,todos,source,parent_session_id) VALUES('tip',0,'new',0,'{}','acp',?)",[&sid]).unwrap();
        let mut r = receipt(&db, &sid);
        r["lineage"] = json!([sid, "tip"]);
        r["entry"]["session_id"] = "tip".into();
        save(&db, &r);
        "tip"
    };
    let summary = append(
        &db,
        target,
        json!({"role":"user","_compressed_summary":true,"display_kind":"hidden","content":"summary"}),
    );
    let prompt = append(&db, target, json!({"role":"user","content":"live"}));
    if lease {
        db.execute(
            "INSERT INTO session_turn_leases VALUES(?,'x',1,9e12)",
            [&sid],
        )
        .unwrap();
    } else {
        admit(&db, &sid, "started", Some(old))
    }
    let result = fork(
        &mut db,
        match choose {
            "summary" => Some(summary),
            "prompt" => Some(prompt),
            "old" => Some(old),
            _ => None,
        },
    );
    match choose {
        "old" => assert_eq!(result.unwrap_err().refusal_reason(), Some("invalid_params")),
        "prompt" => assert_eq!(result.unwrap_err().refusal_reason(), Some("session_busy")),
        _ => {
            let rows = result.unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0]["content"], "summary");
        }
    }
}
#[test]
fn in_place_lease_old() {
    compressed(true, true, "old")
}
#[test]
fn in_place_lease_summary() {
    compressed(true, true, "summary")
}
#[test]
fn in_place_lease_prompt() {
    compressed(true, true, "prompt")
}
#[test]
fn in_place_lease_all() {
    compressed(true, true, "all")
}
#[test]
fn in_place_mark_old() {
    compressed(true, false, "old")
}
#[test]
fn in_place_mark_summary() {
    compressed(true, false, "summary")
}
#[test]
fn in_place_mark_prompt() {
    compressed(true, false, "prompt")
}
#[test]
fn in_place_mark_all() {
    compressed(true, false, "all")
}
#[test]
fn continuation_lease_old() {
    compressed(false, true, "old")
}
#[test]
fn continuation_lease_summary() {
    compressed(false, true, "summary")
}
#[test]
fn continuation_lease_prompt() {
    compressed(false, true, "prompt")
}
#[test]
fn continuation_lease_all() {
    compressed(false, true, "all")
}
#[test]
fn continuation_mark_old() {
    compressed(false, false, "old")
}
#[test]
fn continuation_mark_summary() {
    compressed(false, false, "summary")
}
#[test]
fn continuation_mark_prompt() {
    compressed(false, false, "prompt")
}
#[test]
fn continuation_mark_all() {
    compressed(false, false, "all")
}
fn tools(role: &str, n: usize, cap: usize) {
    let mut db = database();
    let id = append(&db, &root(), json!({"role":role}));
    let mut marks = vec![id];
    for i in 0..n {
        append(&db, &root(), json!({"role":"user","active":0}));
        marks.push(append(&db, &root(), json!({"role":"tool","content":i})));
    }
    append(&db, &root(), json!({"role":"user"}));
    append(&db, &root(), json!({"role":"tool"}));
    if let Some(mark) = marks.get(cap) {
        admit(&db, &root(), "started", Some(*mark))
    }
    let items = fork(&mut db, Some(id)).unwrap();
    assert_eq!(
        items.len(),
        1 + if role == "assistant" { cap.min(n) } else { 0 }
    );
    for (i, v) in items[1..].iter().enumerate() {
        assert_eq!(v["content"], i)
    }
}
#[test]
fn assistant_1_cap_0() {
    tools("assistant", 1, 0)
}
#[test]
fn assistant_1_cap_1() {
    tools("assistant", 1, 1)
}
#[test]
fn assistant_1_cap_2() {
    tools("assistant", 1, 2)
}
#[test]
fn assistant_2_cap_0() {
    tools("assistant", 2, 0)
}
#[test]
fn assistant_2_cap_2() {
    tools("assistant", 2, 2)
}
#[test]
fn assistant_2_cap_3() {
    tools("assistant", 2, 3)
}
#[test]
fn assistant_4_cap_0() {
    tools("assistant", 4, 0)
}
#[test]
fn assistant_4_cap_4() {
    tools("assistant", 4, 4)
}
#[test]
fn assistant_4_cap_5() {
    tools("assistant", 4, 5)
}
#[test]
fn assistant_8_cap_0() {
    tools("assistant", 8, 0)
}
#[test]
fn assistant_8_cap_8() {
    tools("assistant", 8, 8)
}
#[test]
fn assistant_8_cap_9() {
    tools("assistant", 8, 9)
}
#[test]
fn user_1_cap_0() {
    tools("user", 1, 0)
}
#[test]
fn user_1_cap_1() {
    tools("user", 1, 1)
}
#[test]
fn user_1_cap_2() {
    tools("user", 1, 2)
}
#[test]
fn user_2_cap_0() {
    tools("user", 2, 0)
}
#[test]
fn user_2_cap_2() {
    tools("user", 2, 2)
}
#[test]
fn user_2_cap_3() {
    tools("user", 2, 3)
}
#[test]
fn user_4_cap_0() {
    tools("user", 4, 0)
}
#[test]
fn user_4_cap_4() {
    tools("user", 4, 4)
}
#[test]
fn user_4_cap_5() {
    tools("user", 4, 5)
}
#[test]
fn user_8_cap_0() {
    tools("user", 8, 0)
}
#[test]
fn user_8_cap_8() {
    tools("user", 8, 8)
}
#[test]
fn user_8_cap_9() {
    tools("user", 8, 9)
}
#[test]
fn tool_1_cap_0() {
    tools("tool", 1, 0)
}
#[test]
fn tool_1_cap_1() {
    tools("tool", 1, 1)
}
#[test]
fn tool_1_cap_2() {
    tools("tool", 1, 2)
}
#[test]
fn tool_2_cap_0() {
    tools("tool", 2, 0)
}
#[test]
fn tool_2_cap_2() {
    tools("tool", 2, 2)
}
#[test]
fn tool_2_cap_3() {
    tools("tool", 2, 3)
}
#[test]
fn tool_4_cap_0() {
    tools("tool", 4, 0)
}
#[test]
fn tool_4_cap_4() {
    tools("tool", 4, 4)
}
#[test]
fn tool_4_cap_5() {
    tools("tool", 4, 5)
}
#[test]
fn tool_8_cap_0() {
    tools("tool", 8, 0)
}
#[test]
fn tool_8_cap_8() {
    tools("tool", 8, 8)
}
#[test]
fn tool_8_cap_9() {
    tools("tool", 8, 9)
}
#[test]
fn system_1_cap_0() {
    tools("system", 1, 0)
}
#[test]
fn system_1_cap_1() {
    tools("system", 1, 1)
}
#[test]
fn system_1_cap_2() {
    tools("system", 1, 2)
}
#[test]
fn system_2_cap_0() {
    tools("system", 2, 0)
}
#[test]
fn system_2_cap_2() {
    tools("system", 2, 2)
}
#[test]
fn system_2_cap_3() {
    tools("system", 2, 3)
}
#[test]
fn system_4_cap_0() {
    tools("system", 4, 0)
}
#[test]
fn system_4_cap_4() {
    tools("system", 4, 4)
}
#[test]
fn system_4_cap_5() {
    tools("system", 4, 5)
}
#[test]
fn system_8_cap_0() {
    tools("system", 8, 0)
}
#[test]
fn system_8_cap_8() {
    tools("system", 8, 8)
}
#[test]
fn system_8_cap_9() {
    tools("system", 8, 9)
}
#[test]
fn rollback_insert_on_messages() {
    let mut db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute_batch(
        "CREATE TRIGGER reject BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT,'fail');END;",
    )
    .unwrap();
    assert!(fork(&mut db, None).is_err());
    check_clean(&db);
    assert_eq!(count(&db, "messages"), 1);
}
#[test]
fn rollback_insert_on_gateway_routing() {
    let mut db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute_batch("CREATE TRIGGER reject BEFORE INSERT ON gateway_routing BEGIN SELECT RAISE(ABORT,'fail');END;").unwrap();
    assert!(fork(&mut db, None).is_err());
    check_clean(&db);
    assert_eq!(count(&db, "messages"), 1);
}
#[test]
fn rollback_insert_on_state_meta() {
    let mut db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute_batch(
        "CREATE TRIGGER reject BEFORE INSERT ON state_meta BEGIN SELECT RAISE(ABORT,'fail');END;",
    )
    .unwrap();
    assert!(fork(&mut db, None).is_err());
    check_clean(&db);
    assert_eq!(count(&db, "messages"), 1);
}
#[test]
fn rollback_insert_on_sessions() {
    let mut db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute_batch(
        "CREATE TRIGGER reject BEFORE INSERT ON sessions BEGIN SELECT RAISE(ABORT,'fail');END;",
    )
    .unwrap();
    assert!(fork(&mut db, None).is_err());
    check_clean(&db);
    assert_eq!(count(&db, "messages"), 1);
}
#[test]
fn rollback_update_on_sessions() {
    let mut db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute_batch(
        "CREATE TRIGGER reject BEFORE UPDATE ON sessions BEGIN SELECT RAISE(ABORT,'fail');END;",
    )
    .unwrap();
    assert!(fork(&mut db, None).is_err());
    check_clean(&db);
    assert_eq!(count(&db, "messages"), 1);
}
#[test]
fn rollback_update_on_state_meta() {
    let mut db = database();
    append(&db, &root(), json!({"role":"user"}));
    db.execute_batch(
        "CREATE TRIGGER reject BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(ABORT,'fail');END;",
    )
    .unwrap();
    assert!(fork(&mut db, None).is_err());
    check_clean(&db);
    assert_eq!(count(&db, "messages"), 1);
}
#[test]
fn invalid_zero() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":0})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_negative() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":-5})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_too_big() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":99999})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_fraction() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":1.5})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_bool() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":true})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_string() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":"1"})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_null() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":null})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_array() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":[1]})).is_err());
    check_clean(&db)
}
#[test]
fn invalid_object() {
    let mut db = database();
    append(&db, &root(), json!({"role":"assistant"}));
    assert!(commit(&mut db, json!({"through_message_id":{"id":1}})).is_err());
    check_clean(&db)
}

mod publication {
    use super::*;
    fn skip(stage: &str) {
        let mut db = database();
        append(&db, &root(), json!({"role":"user","content":"first"}));
        append(&db, &root(), json!({"role":"assistant","content":"last"}));
        db.execute_batch(&format!(
            "CREATE TRIGGER skip BEFORE {stage} BEGIN SELECT RAISE(IGNORE);END;"
        ))
        .unwrap();
        assert!(fork(&mut db, None).is_err());
        check_clean(&db);
        assert_eq!(count(&db, "messages"), 2);
        db.execute_batch("DROP TRIGGER skip").unwrap();
        assert_eq!(fork(&mut db, None).unwrap().len(), 2);
    }
    #[test]
    fn skip_first() {
        skip("INSERT ON messages WHEN NEW.seq=0")
    }
    #[test]
    fn skip_after_one() {
        skip("INSERT ON messages WHEN NEW.seq=1")
    }
    #[test]
    fn skip_metadata() {
        skip("UPDATE OF row_count ON sessions")
    }
    #[test]
    fn skip_title() {
        skip("UPDATE OF title ON sessions")
    }
    #[test]
    fn skip_picks() {
        skip("UPDATE ON state_meta")
    }
    #[test]
    fn skip_policy_insert() {
        skip("INSERT ON state_meta WHEN NEW.key LIKE 'gateway.local_policy.%'")
    }
    fn verify_history(length: usize, requested: Option<usize>, live: bool) {
        let mut db = database();
        let sid = root();
        let mut ids = vec![];
        let mut expected = vec![];
        for i in 0..length {
            let mut row = json!({"role":if i%2==0{"user"}else{"assistant"},"content":format!("項目 {i} 📝"),"timestamp":i,"message_uid":format!("u-{i}"),"display_order":42});
            ids.push(append(&db, &sid, row.clone()));
            row.as_object_mut().unwrap().remove("display_order");
            row["active"] = 1.into();
            row["compacted"] = 0.into();
            expected.push(row);
        }
        if live {
            admit(&db, &sid, "started", Some(ids.last().copied().unwrap_or(0)));
            append(
                &db,
                &sid,
                json!({"role":"user","content":"not yet answered"}),
            );
        }
        let through = requested.map(|index| ids[index]);
        if let Some(i) = requested {
            expected.truncate(i + 1)
        }
        let history = fork(&mut db, through).unwrap();
        assert_eq!(history, expected);
        let child: String = db
            .query_row(
                "SELECT id FROM sessions WHERE parent_session_id=?",
                [&sid],
                |r| r.get(0),
            )
            .unwrap();
        let (count,phase,mark,last):(usize,String,i64,i64)=db.query_row("SELECT row_count,phase,json_extract(model_config,'$._fork_after_row_id'),coalesce((SELECT max(rowid) FROM messages WHERE session_id=?1),0) FROM sessions WHERE id=?1",[&child],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
        assert_eq!(count, history.len());
        assert_eq!(phase, if count == 0 { "new" } else { "complete" });
        assert_eq!(mark, last);
        assert_eq!(
            receipt(&db, &child)["policy"]["edit_approval_policy"],
            "ask"
        );
    }
    macro_rules! sizes {
        ($name:ident,$n:literal) => {
            mod $name {
                use super::*;
                #[test]
                fn whole() {
                    verify_history($n, None, false)
                }
                #[test]
                fn before_running() {
                    verify_history($n, None, true)
                }
                #[test]
                fn first_only() {
                    verify_history($n, Some(0), false)
                }
                #[test]
                fn middle() {
                    verify_history($n, Some($n / 2), true)
                }
                #[test]
                fn last() {
                    verify_history($n, Some($n - 1), true)
                }
            }
        };
    }
    #[test]
    fn empty() {
        verify_history(0, None, false)
    }
    #[test]
    fn no_completed_turn() {
        verify_history(0, None, true)
    }
    sizes!(pair, 2);
    sizes!(odd, 3);
    sizes!(short, 10);
    sizes!(below_page, 99);
    sizes!(page, 100);
    sizes!(above_page, 101);
    sizes!(below_chunk, 499);
    sizes!(chunk, 500);
    sizes!(above_chunk, 501);
    sizes!(double_chunk, 1000);
    sizes!(large, 1025);
    #[test]
    fn same_parent_multiple_forks() {
        let mut db = database();
        let sid = root();
        let mut prior = vec![];
        for i in 0..4 {
            append(&db, &sid, json!({"role":"user","content":i}));
            let r = mutate_runtime_session(
                &mut db,
                4,
                "owner",
                &sid,
                &format!("child-{i}"),
                i,
                &json!({"operation":"branch","payload":{}}),
                Some(0),
            )
            .unwrap();
            let child = r["result"]["branched_session_id"].as_str().unwrap();
            let title: String = db
                .query_row("SELECT title FROM sessions WHERE id=?", [child], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(title, format!("親 #{}", i + 2));
            prior.push(child.to_owned());
        }
        for (i, child) in prior.iter().enumerate() {
            assert_eq!(rows(&db, child).len(), i + 1)
        }
    }
}
