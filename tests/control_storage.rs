#[path = "transfer/automation.rs"]
mod fixture;
use amateras_agent::gateway::session_control_actions::{
    apply_action, read_snapshot, Change, Effect,
};
use fixture::*;
use rusqlite::Connection;
use serde_json::{json, Value};
fn act(db: &mut Connection, name: &str, args: Value) -> Change {
    let change = apply_action(db, "root", name, &args, 100., |_| Ok(None)).unwrap();
    assert_eq!(
        change.result["control"],
        read_snapshot(db, "root", 100.).unwrap()
    );
    assert_eq!(change.result["dispatch"]["type"], "exec");
    assert_eq!(change.result["dispatch"].as_object().unwrap().len(), 5);
    change
}

use amateras_agent::{
    hermes_cli::goal_command::resume_token,
    session_rules::automation::{goal_round_key, GoalState},
};
fn reject(db: &mut Connection, action: &str, args: Value, reason: &str) {
    let old = get(db, "goal:root");
    let e = apply_action(db, "root", action, &args, 23., |_| {
        assert_eq!(reason, "storage_unavailable");
        Ok(None)
    })
    .err()
    .unwrap();
    assert_eq!(e.reason, reason);
    assert_eq!(get(db, "goal:root"), old);
    assert!(db.is_autocommit());
}
#[test]
fn edit_preserves_identity() {
    let mut db = seed();
    let key = goal_round_key(&GoalState::from_json(&get(&db, "goal:root").to_string()).unwrap());
    for (from, to) in [("修正", "空白"), ("空白", "確認")] {
        let c = act(
            &mut db,
            "goal.edit",
            json!({"text":format!("  {to}  "),"expected_title":from,"expected_created_at":12.5}),
        );
        assert_eq!(c.result["control"]["goal"]["title"], to);
        assert_eq!(c.effect, None);
        let stored = get(&db, "goal:root");
        assert_eq!(stored["edited_round_key"], key);
        assert_eq!(stored["custom"], "retained");
        assert_eq!(stored["evidence"]["A"][1], "private");
        assert!(!c.result.to_string().contains("private"));
    }
}
#[test]
fn criteria() {
    let mut db = seed();
    let added = act(
        &mut db,
        "subgoal.add",
        json!({"text":"　C ","expected_title":"修正","expected_created_at":12.5}),
    );
    assert_eq!(added.result["dispatch"]["output"], "✓ Added subgoal 3: C");
    let removed = act(&mut db, "subgoal.remove", json!({"index":1}));
    assert_eq!(
        removed.result["control"]["goal"]["subgoals"],
        json!(["B", "C"])
    );
    let record = get(&db, "goal:root");
    assert_eq!(record["evidence"], json!({}));
    assert_eq!(record["criteria_initialized"], true);
    for expected in ["✓ Cleared 2 subgoals.", "No subgoals to clear."] {
        let c = act(&mut db, "subgoal.clear", json!({}));
        assert_eq!(c.result["dispatch"]["output"], expected);
    }
}
#[test]
fn resume_with_prompt() {
    let mut db = seed();
    let c = apply_action(&mut db, "root", "goal.resume", &json!({}), 100., |s| {
        assert_eq!(s["round"], 4);
        Ok(Some("次へ".into()))
    })
    .unwrap();
    let r = &c.result;
    assert_eq!(r["dispatch"]["type"], "send");
    assert_eq!(r["dispatch"]["message"], "次へ");
    assert_eq!(r["dispatch"]["display"], "/goal resume");
    assert_eq!(
        r["goal_resume"],
        resume_token(&get(&db, "goal:root"), "次へ")
    );
    assert!(r["dispatch"]["notice"].as_str().unwrap().contains("5 more"));
}
#[test]
fn exhausted() {
    let mut db = seed();
    let mut g = get(&db, "goal:root");
    g["turns_used"] = 7.into();
    put(&db, "goal:root", g);
    let c = act(&mut db, "goal.resume", json!({}));
    assert_eq!(c.result["control"]["goal"]["turns_used"], 0);
    assert_eq!(get(&db, "goal:root")["round"], 4);
}
#[test]
fn clear_then_read() {
    let mut db = seed();
    let c = act(&mut db, "goal.clear", json!({}));
    assert_eq!(c.effect, Some(Effect::ClearGoalContinuations));
    assert!(c.result["control"]["goal"].is_null());
    assert_eq!(c.result["control"]["loop"]["deferred_by_goal"], false);
    assert_eq!(get(&db, "goal:root")["status"], "cleared");
}
#[test]
fn passive_poll() {
    let db = seed();
    let mut g = get(&db, "goal:root");
    g["waiting_until"] = 50.into();
    g["waiting_reason"] = "job".into();
    put(&db, "goal:root", g.clone());
    let count = db.total_changes();
    for now in [49., 50., 51.] {
        let v = read_snapshot(&db, "root", now).unwrap();
        assert_eq!(v["loop"]["deferred_by_goal"], now >= 50.);
    }
    assert_eq!(db.total_changes(), count);
    assert_eq!(get(&db, "goal:root"), g);
}
#[test]
fn nonfinite() {
    let mut db = seed();
    let g = get(&db, "goal:root");
    for now in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(read_snapshot(&db, "root", now).is_err());
        assert!(
            apply_action(&mut db, "root", "goal.clear", &json!({}), now, |_| panic!()).is_err()
        );
    }
    assert_eq!(get(&db, "goal:root"), g);
}
#[test]
fn no_such_schema() {
    let db = Connection::open_in_memory().unwrap();
    assert_eq!(
        read_snapshot(&db, "root", 1.).unwrap_err().reason,
        "storage_unavailable"
    );
}
#[test]
fn outer_transaction() {
    let mut db = seed();
    db.execute_batch("BEGIN").unwrap();
    reject_in_outer(&mut db);
    assert!(!db.is_autocommit());
    db.execute_batch("ROLLBACK").unwrap();
}
fn reject_in_outer(db: &mut Connection) {
    assert!(apply_action(db, "root", "goal.pause", &json!({}), 1., |_| panic!()).is_err());
    assert_eq!(get(db, "goal:root")["status"], "active");
}
#[test]
fn missing_records() {
    let db = database();
    assert_eq!(read_snapshot(&db, "root", 0.).unwrap()["revision"], "");
}
mod wait_pause {
    use super::*;
    #[test]
    fn waiting_on_pid() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_on_pid"] = json!(80);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.pause", json!({}));
        assert_eq!(c.effect, Some(Effect::ClearGoalContinuations));
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "paused");
    }
    #[test]
    fn waiting_on_session() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_on_session"] = json!("child");
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.pause", json!({}));
        assert_eq!(c.effect, Some(Effect::ClearGoalContinuations));
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "paused");
    }
    #[test]
    fn waiting_until() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_until"] = json!(200);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.pause", json!({}));
        assert_eq!(c.effect, Some(Effect::ClearGoalContinuations));
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "paused");
    }
    #[test]
    fn expired() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_until"] = json!(10);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.pause", json!({}));
        assert_eq!(c.effect, Some(Effect::ClearGoalContinuations));
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "paused");
    }
}
mod wait_unwait {
    use super::*;
    #[test]
    fn waiting_on_pid() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_on_pid"] = json!(80);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.unwait", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
    #[test]
    fn waiting_on_session() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_on_session"] = json!("child");
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.unwait", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
    #[test]
    fn waiting_until() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_until"] = json!(200);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.unwait", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
    #[test]
    fn expired() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_until"] = json!(10);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.unwait", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
}
mod wait_resume {
    use super::*;
    #[test]
    fn waiting_on_pid() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_on_pid"] = json!(80);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.resume", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
    #[test]
    fn waiting_on_session() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_on_session"] = json!("child");
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.resume", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
    #[test]
    fn waiting_until() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_until"] = json!(200);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.resume", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
    #[test]
    fn expired() {
        let mut db = seed();
        let mut g = get(&db, "goal:root");
        g["waiting_until"] = json!(10);
        g["waiting_reason"] = "reply".into();
        put(&db, "goal:root", g);
        let c = act(&mut db, "goal.resume", json!({}));
        assert_eq!(c.effect, None);
        let g = get(&db, "goal:root");
        assert!(g["waiting_on_pid"].is_null());
        assert!(g["waiting_on_session"].is_null());
        assert!(g["waiting_reason"].is_null());
        assert_eq!(g["waiting_until"], 0.0);
        assert_eq!(g["status"], "active");
    }
}
mod goal_pause {
    use super::*;
    const ACTION: &str = "goal.pause";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod goal_resume {
    use super::*;
    const ACTION: &str = "goal.resume";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod goal_clear {
    use super::*;
    const ACTION: &str = "goal.clear";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod goal_unwait {
    use super::*;
    const ACTION: &str = "goal.unwait";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
}
mod goal_edit {
    use super::*;
    const ACTION: &str = "goal.edit";
    fn args() -> Value {
        json!({"expected_title":"修正","text":"確認"})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
    #[test]
    fn done() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"done"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
    #[test]
    fn cleared() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"cleared"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
    #[test]
    fn stale() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":"旧","text":"確認"}),
            "invalid_params",
        );
    }
    #[test]
    fn recreated() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":"修正","text":"確認","expected_created_at":13}),
            "invalid_params",
        );
    }
    #[test]
    fn boolean() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":"修正","text":"確認","expected_created_at":true}),
            "invalid_params",
        );
    }
    #[test]
    fn string() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":"修正","text":"確認","expected_created_at":"12.5"}),
            "invalid_params",
        );
    }
    #[test]
    fn blank() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":"修正","text":"　 "}),
            "invalid_params",
        );
    }
    #[test]
    fn array() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":"修正","text":["text"]}),
            "invalid_params",
        );
    }
    #[test]
    fn numeric() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":1,"text":"確認"}),
            "invalid_params",
        );
    }
    #[test]
    fn null_guard() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"expected_title":null,"text":"確認"}),
            "invalid_params",
        );
    }
}
mod subgoal_add {
    use super::*;
    const ACTION: &str = "subgoal.add";
    fn args() -> Value {
        json!({"text":"C"})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
    #[test]
    fn done() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"done"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
    #[test]
    fn cleared() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"cleared"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
    #[test]
    fn stale() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"text":"C","expected_title":"旧"}),
            "invalid_params",
        );
    }
    #[test]
    fn recreated() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"text":"C","expected_created_at":13}),
            "invalid_params",
        );
    }
    #[test]
    fn boolean() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"text":"C","expected_created_at":true}),
            "invalid_params",
        );
    }
    #[test]
    fn string() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"text":"C","expected_created_at":"12.5"}),
            "invalid_params",
        );
    }
    #[test]
    fn blank() {
        let mut db = seed();
        reject(&mut db, ACTION, json!({"text":"　 "}), "invalid_params");
    }
    #[test]
    fn array() {
        let mut db = seed();
        reject(&mut db, ACTION, json!({"text":["text"]}), "invalid_params");
    }
    #[test]
    fn numeric() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"text":"C","expected_title":1}),
            "invalid_params",
        );
    }
    #[test]
    fn null_guard() {
        let mut db = seed();
        reject(
            &mut db,
            ACTION,
            json!({"text":"C","expected_title":null}),
            "invalid_params",
        );
    }
}
mod subgoal_remove {
    use super::*;
    const ACTION: &str = "subgoal.remove";
    fn args() -> Value {
        json!({"index":1})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
    #[test]
    fn done() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"done"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
    #[test]
    fn cleared() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"cleared"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
}
mod subgoal_clear {
    use super::*;
    const ACTION: &str = "subgoal.clear";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "goal:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "goal:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "goal:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
    #[test]
    fn done() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"done"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
    #[test]
    fn cleared() {
        let mut db = seed();
        put(&db, "goal:root", json!({"goal":"修正","status":"cleared"}));
        reject(&mut db, ACTION, args(), "goal_not_active");
    }
}
mod loop_pause {
    use super::*;
    const ACTION: &str = "loop.pause";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "loop:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "loop:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "loop:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod loop_resume {
    use super::*;
    const ACTION: &str = "loop.resume";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "loop:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "loop:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "loop:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod loop_stop {
    use super::*;
    const ACTION: &str = "loop.stop";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "loop:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "heartbeat:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "loop:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "loop:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod heartbeat_pause {
    use super::*;
    const ACTION: &str = "heartbeat.pause";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "heartbeat:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "loop:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "heartbeat:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "heartbeat:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod heartbeat_resume {
    use super::*;
    const ACTION: &str = "heartbeat.resume";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "heartbeat:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "loop:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "heartbeat:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "heartbeat:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
mod heartbeat_clear {
    use super::*;
    const ACTION: &str = "heartbeat.clear";
    fn args() -> Value {
        json!({})
    }
    #[test]
    fn compression() {
        let mut db = seed();
        db.execute_batch("UPDATE sessions SET end_reason='compression';INSERT INTO sessions(id,parent_session_id,source,started_at,end_reason) VALUES('middle','root','cli',2,'compression'),('tip','middle','cli',3,NULL),('tool','middle','tool',4,NULL);INSERT INTO state_meta SELECT replace(key,':root',':tip'),value FROM state_meta;").unwrap();
        let mut g = get(&db, "goal:tip");
        g["waiting_until"] = json!(200);
        put(&db, "goal:tip", g);
        let key = "heartbeat:root";
        let original = get(&db, key);
        let c = act(&mut db, ACTION, args());
        assert_eq!(c.target, "tip");
        assert_eq!(get(&db, key), original);
        assert_ne!(get(&db, &key.replace("root", "tip")), original);
    }
    #[test]
    fn invalid_companion_rolls_back() {
        let mut db = seed();
        let key = "loop:root";
        db.execute("UPDATE state_meta SET value='not json' WHERE key=?", [key])
            .unwrap();
        let before = get(&db, "heartbeat:root");
        let e = apply_action(&mut db, "root", ACTION, &args(), 100., |_| Ok(None))
            .err()
            .unwrap();
        assert_eq!(e.reason, "storage_unavailable");
        assert_eq!(get(&db, "heartbeat:root"), before);
        assert!(db.is_autocommit());
    }
    #[test]
    fn rejects_extra() {
        let mut db = seed();
        let mut p = args();
        p["extra"] = true.into();
        reject(&mut db, ACTION, p, "invalid_params");
    }
    #[test]
    fn write_refused() {
        let mut db = seed();
        db.execute_batch(
            "CREATE TRIGGER deny BEFORE UPDATE ON state_meta BEGIN SELECT RAISE(IGNORE);END;",
        )
        .unwrap();
        reject(&mut db, ACTION, args(), "storage_unavailable");
    }
}
