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

fn set_status(db: &Connection, key: &str, status: &str) {
    if status == "missing" {
        db.execute("DELETE FROM state_meta WHERE key=?", [key])
            .unwrap();
    } else {
        let mut r = get(db, key);
        r["status"] = status.into();
        put(db, key, r);
    }
}
fn exercise(name: &str, ls: &str, hs: &str, expected: Option<Effect>) {
    let mut db = seed();
    set_status(&db, "loop:root", ls);
    set_status(&db, "heartbeat:root", hs);
    let original = get(&db, "goal:root");
    let before = read_snapshot(&db, "root", 1.).unwrap();
    let change = act(&mut db, name, json!({}));
    let view = &change.result["control"];
    assert_eq!(change.effect, expected);
    assert_eq!(get(&db, "goal:root"), original);
    assert!(!change.result.to_string().contains("private"));
    let out = change.result["dispatch"]["output"].as_str().unwrap();
    match expected {
        None => {
            assert_eq!(view, &before);
            assert!(out.starts_with("No "));
        }
        Some(Effect::LoopPaused | Effect::LoopResumed | Effect::LoopStopped) => {
            assert_eq!(view["heartbeat"], before["heartbeat"]);
            let row = get(&db, "loop:root");
            assert_eq!(row["custom"], "retained");
            assert_eq!(row["route"]["chat_id"], "private");
            assert_eq!(row["ticks_fired"], 4);
            if name == "loop.stop" {
                assert!(view["loop"].is_null());
                assert_eq!(row["status"], "cleared");
                assert_eq!(out, "✓ Loop stopped.");
                return;
            }
            assert_eq!(row["queued_turn"], "");
            assert_eq!(row["awaiting_response"], false);
            assert!(out.contains("点検"));
            if name == "loop.pause" {
                assert_eq!(row["status"], "paused");
                assert_eq!(row["paused_reason"], "user-paused");
                assert_eq!(row["next_due_at"], 4);
            } else {
                assert_eq!(row["status"], "active");
                assert!(row["paused_reason"].is_null());
                assert_eq!(row["next_due_at"], 105.);
                assert_eq!(view["loop"]["deferred_by_goal"], true);
            }
        }
        Some(Effect::HeartbeatPaused | Effect::HeartbeatResumed | Effect::HeartbeatStopped) => {
            assert_eq!(view["loop"], before["loop"]);
            let row = get(&db, "heartbeat:root");
            assert_eq!(row["custom"], "retained");
            assert_eq!(row["fire_count"], 7);
            assert_eq!(row["created_at"], 1);
            if name.ends_with("resume") {
                assert_eq!(row["status"], "active");
                assert_eq!(row["last_fired_at"], 100.);
                assert!(out.contains("every 1h"));
                assert!(out.contains("定期"));
            } else if name.ends_with("pause") {
                assert_eq!(row["status"], "paused");
                assert_eq!(row["last_fired_at"], 2);
                assert!(out.contains("定期"));
            } else {
                assert_eq!(row["status"], "cleared");
                assert!(view["heartbeat"].is_null());
                assert_eq!(out, "✓ Loop stopped.");
            }
        }
        _ => panic!("unexpected goal mutation"),
    }
}
mod loop_pause {
    use super::*;
    #[test]
    fn loop_active_heartbeat_active() {
        exercise("loop.pause", "active", "active", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_active_heartbeat_paused() {
        exercise("loop.pause", "active", "paused", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_active_heartbeat_done() {
        exercise("loop.pause", "active", "done", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_active_heartbeat_cleared() {
        exercise("loop.pause", "active", "cleared", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_active_heartbeat_missing() {
        exercise("loop.pause", "active", "missing", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_paused_heartbeat_active() {
        exercise("loop.pause", "paused", "active", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_paused_heartbeat_paused() {
        exercise("loop.pause", "paused", "paused", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_paused_heartbeat_done() {
        exercise("loop.pause", "paused", "done", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_paused_heartbeat_cleared() {
        exercise("loop.pause", "paused", "cleared", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_paused_heartbeat_missing() {
        exercise("loop.pause", "paused", "missing", Some(Effect::LoopPaused));
    }
    #[test]
    fn loop_done_heartbeat_active() {
        exercise(
            "loop.pause",
            "done",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_done_heartbeat_paused() {
        exercise(
            "loop.pause",
            "done",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_done_heartbeat_done() {
        exercise("loop.pause", "done", "done", None);
    }
    #[test]
    fn loop_done_heartbeat_cleared() {
        exercise("loop.pause", "done", "cleared", None);
    }
    #[test]
    fn loop_done_heartbeat_missing() {
        exercise("loop.pause", "done", "missing", None);
    }
    #[test]
    fn loop_cleared_heartbeat_active() {
        exercise(
            "loop.pause",
            "cleared",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_paused() {
        exercise(
            "loop.pause",
            "cleared",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_done() {
        exercise("loop.pause", "cleared", "done", None);
    }
    #[test]
    fn loop_cleared_heartbeat_cleared() {
        exercise("loop.pause", "cleared", "cleared", None);
    }
    #[test]
    fn loop_cleared_heartbeat_missing() {
        exercise("loop.pause", "cleared", "missing", None);
    }
    #[test]
    fn loop_missing_heartbeat_active() {
        exercise(
            "loop.pause",
            "missing",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_missing_heartbeat_paused() {
        exercise(
            "loop.pause",
            "missing",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_missing_heartbeat_done() {
        exercise("loop.pause", "missing", "done", None);
    }
    #[test]
    fn loop_missing_heartbeat_cleared() {
        exercise("loop.pause", "missing", "cleared", None);
    }
    #[test]
    fn loop_missing_heartbeat_missing() {
        exercise("loop.pause", "missing", "missing", None);
    }
}
mod loop_resume {
    use super::*;
    #[test]
    fn loop_active_heartbeat_active() {
        exercise("loop.resume", "active", "active", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_active_heartbeat_paused() {
        exercise("loop.resume", "active", "paused", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_active_heartbeat_done() {
        exercise("loop.resume", "active", "done", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_active_heartbeat_cleared() {
        exercise(
            "loop.resume",
            "active",
            "cleared",
            Some(Effect::LoopResumed),
        );
    }
    #[test]
    fn loop_active_heartbeat_missing() {
        exercise(
            "loop.resume",
            "active",
            "missing",
            Some(Effect::LoopResumed),
        );
    }
    #[test]
    fn loop_paused_heartbeat_active() {
        exercise("loop.resume", "paused", "active", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_paused_heartbeat_paused() {
        exercise("loop.resume", "paused", "paused", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_paused_heartbeat_done() {
        exercise("loop.resume", "paused", "done", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_paused_heartbeat_cleared() {
        exercise(
            "loop.resume",
            "paused",
            "cleared",
            Some(Effect::LoopResumed),
        );
    }
    #[test]
    fn loop_paused_heartbeat_missing() {
        exercise(
            "loop.resume",
            "paused",
            "missing",
            Some(Effect::LoopResumed),
        );
    }
    #[test]
    fn loop_done_heartbeat_active() {
        exercise("loop.resume", "done", "active", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_done_heartbeat_paused() {
        exercise("loop.resume", "done", "paused", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_done_heartbeat_done() {
        exercise("loop.resume", "done", "done", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_done_heartbeat_cleared() {
        exercise("loop.resume", "done", "cleared", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_done_heartbeat_missing() {
        exercise("loop.resume", "done", "missing", Some(Effect::LoopResumed));
    }
    #[test]
    fn loop_cleared_heartbeat_active() {
        exercise(
            "loop.resume",
            "cleared",
            "active",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_paused() {
        exercise(
            "loop.resume",
            "cleared",
            "paused",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_done() {
        exercise("loop.resume", "cleared", "done", None);
    }
    #[test]
    fn loop_cleared_heartbeat_cleared() {
        exercise("loop.resume", "cleared", "cleared", None);
    }
    #[test]
    fn loop_cleared_heartbeat_missing() {
        exercise("loop.resume", "cleared", "missing", None);
    }
    #[test]
    fn loop_missing_heartbeat_active() {
        exercise(
            "loop.resume",
            "missing",
            "active",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_missing_heartbeat_paused() {
        exercise(
            "loop.resume",
            "missing",
            "paused",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_missing_heartbeat_done() {
        exercise("loop.resume", "missing", "done", None);
    }
    #[test]
    fn loop_missing_heartbeat_cleared() {
        exercise("loop.resume", "missing", "cleared", None);
    }
    #[test]
    fn loop_missing_heartbeat_missing() {
        exercise("loop.resume", "missing", "missing", None);
    }
}
mod loop_stop {
    use super::*;
    #[test]
    fn loop_active_heartbeat_active() {
        exercise("loop.stop", "active", "active", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_active_heartbeat_paused() {
        exercise("loop.stop", "active", "paused", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_active_heartbeat_done() {
        exercise("loop.stop", "active", "done", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_active_heartbeat_cleared() {
        exercise("loop.stop", "active", "cleared", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_active_heartbeat_missing() {
        exercise("loop.stop", "active", "missing", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_paused_heartbeat_active() {
        exercise("loop.stop", "paused", "active", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_paused_heartbeat_paused() {
        exercise("loop.stop", "paused", "paused", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_paused_heartbeat_done() {
        exercise("loop.stop", "paused", "done", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_paused_heartbeat_cleared() {
        exercise("loop.stop", "paused", "cleared", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_paused_heartbeat_missing() {
        exercise("loop.stop", "paused", "missing", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_done_heartbeat_active() {
        exercise(
            "loop.stop",
            "done",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_done_heartbeat_paused() {
        exercise(
            "loop.stop",
            "done",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_done_heartbeat_done() {
        exercise("loop.stop", "done", "done", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_done_heartbeat_cleared() {
        exercise("loop.stop", "done", "cleared", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_done_heartbeat_missing() {
        exercise("loop.stop", "done", "missing", Some(Effect::LoopStopped));
    }
    #[test]
    fn loop_cleared_heartbeat_active() {
        exercise(
            "loop.stop",
            "cleared",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_paused() {
        exercise(
            "loop.stop",
            "cleared",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_done() {
        exercise("loop.stop", "cleared", "done", None);
    }
    #[test]
    fn loop_cleared_heartbeat_cleared() {
        exercise("loop.stop", "cleared", "cleared", None);
    }
    #[test]
    fn loop_cleared_heartbeat_missing() {
        exercise("loop.stop", "cleared", "missing", None);
    }
    #[test]
    fn loop_missing_heartbeat_active() {
        exercise(
            "loop.stop",
            "missing",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_missing_heartbeat_paused() {
        exercise(
            "loop.stop",
            "missing",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_missing_heartbeat_done() {
        exercise("loop.stop", "missing", "done", None);
    }
    #[test]
    fn loop_missing_heartbeat_cleared() {
        exercise("loop.stop", "missing", "cleared", None);
    }
    #[test]
    fn loop_missing_heartbeat_missing() {
        exercise("loop.stop", "missing", "missing", None);
    }
}
mod heartbeat_pause {
    use super::*;
    #[test]
    fn loop_active_heartbeat_active() {
        exercise(
            "heartbeat.pause",
            "active",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_active_heartbeat_paused() {
        exercise(
            "heartbeat.pause",
            "active",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_active_heartbeat_done() {
        exercise("heartbeat.pause", "active", "done", None);
    }
    #[test]
    fn loop_active_heartbeat_cleared() {
        exercise("heartbeat.pause", "active", "cleared", None);
    }
    #[test]
    fn loop_active_heartbeat_missing() {
        exercise("heartbeat.pause", "active", "missing", None);
    }
    #[test]
    fn loop_paused_heartbeat_active() {
        exercise(
            "heartbeat.pause",
            "paused",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_paused_heartbeat_paused() {
        exercise(
            "heartbeat.pause",
            "paused",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_paused_heartbeat_done() {
        exercise("heartbeat.pause", "paused", "done", None);
    }
    #[test]
    fn loop_paused_heartbeat_cleared() {
        exercise("heartbeat.pause", "paused", "cleared", None);
    }
    #[test]
    fn loop_paused_heartbeat_missing() {
        exercise("heartbeat.pause", "paused", "missing", None);
    }
    #[test]
    fn loop_done_heartbeat_active() {
        exercise(
            "heartbeat.pause",
            "done",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_done_heartbeat_paused() {
        exercise(
            "heartbeat.pause",
            "done",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_done_heartbeat_done() {
        exercise("heartbeat.pause", "done", "done", None);
    }
    #[test]
    fn loop_done_heartbeat_cleared() {
        exercise("heartbeat.pause", "done", "cleared", None);
    }
    #[test]
    fn loop_done_heartbeat_missing() {
        exercise("heartbeat.pause", "done", "missing", None);
    }
    #[test]
    fn loop_cleared_heartbeat_active() {
        exercise(
            "heartbeat.pause",
            "cleared",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_paused() {
        exercise(
            "heartbeat.pause",
            "cleared",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_done() {
        exercise("heartbeat.pause", "cleared", "done", None);
    }
    #[test]
    fn loop_cleared_heartbeat_cleared() {
        exercise("heartbeat.pause", "cleared", "cleared", None);
    }
    #[test]
    fn loop_cleared_heartbeat_missing() {
        exercise("heartbeat.pause", "cleared", "missing", None);
    }
    #[test]
    fn loop_missing_heartbeat_active() {
        exercise(
            "heartbeat.pause",
            "missing",
            "active",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_missing_heartbeat_paused() {
        exercise(
            "heartbeat.pause",
            "missing",
            "paused",
            Some(Effect::HeartbeatPaused),
        );
    }
    #[test]
    fn loop_missing_heartbeat_done() {
        exercise("heartbeat.pause", "missing", "done", None);
    }
    #[test]
    fn loop_missing_heartbeat_cleared() {
        exercise("heartbeat.pause", "missing", "cleared", None);
    }
    #[test]
    fn loop_missing_heartbeat_missing() {
        exercise("heartbeat.pause", "missing", "missing", None);
    }
}
mod heartbeat_resume {
    use super::*;
    #[test]
    fn loop_active_heartbeat_active() {
        exercise(
            "heartbeat.resume",
            "active",
            "active",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_active_heartbeat_paused() {
        exercise(
            "heartbeat.resume",
            "active",
            "paused",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_active_heartbeat_done() {
        exercise("heartbeat.resume", "active", "done", None);
    }
    #[test]
    fn loop_active_heartbeat_cleared() {
        exercise("heartbeat.resume", "active", "cleared", None);
    }
    #[test]
    fn loop_active_heartbeat_missing() {
        exercise("heartbeat.resume", "active", "missing", None);
    }
    #[test]
    fn loop_paused_heartbeat_active() {
        exercise(
            "heartbeat.resume",
            "paused",
            "active",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_paused_heartbeat_paused() {
        exercise(
            "heartbeat.resume",
            "paused",
            "paused",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_paused_heartbeat_done() {
        exercise("heartbeat.resume", "paused", "done", None);
    }
    #[test]
    fn loop_paused_heartbeat_cleared() {
        exercise("heartbeat.resume", "paused", "cleared", None);
    }
    #[test]
    fn loop_paused_heartbeat_missing() {
        exercise("heartbeat.resume", "paused", "missing", None);
    }
    #[test]
    fn loop_done_heartbeat_active() {
        exercise(
            "heartbeat.resume",
            "done",
            "active",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_done_heartbeat_paused() {
        exercise(
            "heartbeat.resume",
            "done",
            "paused",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_done_heartbeat_done() {
        exercise("heartbeat.resume", "done", "done", None);
    }
    #[test]
    fn loop_done_heartbeat_cleared() {
        exercise("heartbeat.resume", "done", "cleared", None);
    }
    #[test]
    fn loop_done_heartbeat_missing() {
        exercise("heartbeat.resume", "done", "missing", None);
    }
    #[test]
    fn loop_cleared_heartbeat_active() {
        exercise(
            "heartbeat.resume",
            "cleared",
            "active",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_paused() {
        exercise(
            "heartbeat.resume",
            "cleared",
            "paused",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_done() {
        exercise("heartbeat.resume", "cleared", "done", None);
    }
    #[test]
    fn loop_cleared_heartbeat_cleared() {
        exercise("heartbeat.resume", "cleared", "cleared", None);
    }
    #[test]
    fn loop_cleared_heartbeat_missing() {
        exercise("heartbeat.resume", "cleared", "missing", None);
    }
    #[test]
    fn loop_missing_heartbeat_active() {
        exercise(
            "heartbeat.resume",
            "missing",
            "active",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_missing_heartbeat_paused() {
        exercise(
            "heartbeat.resume",
            "missing",
            "paused",
            Some(Effect::HeartbeatResumed),
        );
    }
    #[test]
    fn loop_missing_heartbeat_done() {
        exercise("heartbeat.resume", "missing", "done", None);
    }
    #[test]
    fn loop_missing_heartbeat_cleared() {
        exercise("heartbeat.resume", "missing", "cleared", None);
    }
    #[test]
    fn loop_missing_heartbeat_missing() {
        exercise("heartbeat.resume", "missing", "missing", None);
    }
}
mod heartbeat_clear {
    use super::*;
    #[test]
    fn loop_active_heartbeat_active() {
        exercise(
            "heartbeat.clear",
            "active",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_active_heartbeat_paused() {
        exercise(
            "heartbeat.clear",
            "active",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_active_heartbeat_done() {
        exercise("heartbeat.clear", "active", "done", None);
    }
    #[test]
    fn loop_active_heartbeat_cleared() {
        exercise("heartbeat.clear", "active", "cleared", None);
    }
    #[test]
    fn loop_active_heartbeat_missing() {
        exercise("heartbeat.clear", "active", "missing", None);
    }
    #[test]
    fn loop_paused_heartbeat_active() {
        exercise(
            "heartbeat.clear",
            "paused",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_paused_heartbeat_paused() {
        exercise(
            "heartbeat.clear",
            "paused",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_paused_heartbeat_done() {
        exercise("heartbeat.clear", "paused", "done", None);
    }
    #[test]
    fn loop_paused_heartbeat_cleared() {
        exercise("heartbeat.clear", "paused", "cleared", None);
    }
    #[test]
    fn loop_paused_heartbeat_missing() {
        exercise("heartbeat.clear", "paused", "missing", None);
    }
    #[test]
    fn loop_done_heartbeat_active() {
        exercise(
            "heartbeat.clear",
            "done",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_done_heartbeat_paused() {
        exercise(
            "heartbeat.clear",
            "done",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_done_heartbeat_done() {
        exercise("heartbeat.clear", "done", "done", None);
    }
    #[test]
    fn loop_done_heartbeat_cleared() {
        exercise("heartbeat.clear", "done", "cleared", None);
    }
    #[test]
    fn loop_done_heartbeat_missing() {
        exercise("heartbeat.clear", "done", "missing", None);
    }
    #[test]
    fn loop_cleared_heartbeat_active() {
        exercise(
            "heartbeat.clear",
            "cleared",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_paused() {
        exercise(
            "heartbeat.clear",
            "cleared",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_cleared_heartbeat_done() {
        exercise("heartbeat.clear", "cleared", "done", None);
    }
    #[test]
    fn loop_cleared_heartbeat_cleared() {
        exercise("heartbeat.clear", "cleared", "cleared", None);
    }
    #[test]
    fn loop_cleared_heartbeat_missing() {
        exercise("heartbeat.clear", "cleared", "missing", None);
    }
    #[test]
    fn loop_missing_heartbeat_active() {
        exercise(
            "heartbeat.clear",
            "missing",
            "active",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_missing_heartbeat_paused() {
        exercise(
            "heartbeat.clear",
            "missing",
            "paused",
            Some(Effect::HeartbeatStopped),
        );
    }
    #[test]
    fn loop_missing_heartbeat_done() {
        exercise("heartbeat.clear", "missing", "done", None);
    }
    #[test]
    fn loop_missing_heartbeat_cleared() {
        exercise("heartbeat.clear", "missing", "cleared", None);
    }
    #[test]
    fn loop_missing_heartbeat_missing() {
        exercise("heartbeat.clear", "missing", "missing", None);
    }
}
#[test]
fn rearm_fraction() {
    let mut db = seed();
    put(
        &db,
        "loop:root",
        json!({"prompt":"probe","current_delay":0.25,"interval_seconds":60,"mode":"self_paced","paused_reason":"idle"}),
    );
    let change = act(&mut db, "loop.resume", json!({}));
    assert_eq!(
        change.result["control"]["loop"]["next_due_at"].as_f64(),
        Some(100.25)
    );
    assert!(change.result["dispatch"]["output"]
        .as_str()
        .unwrap()
        .contains("self-paced"));
}
#[test]
fn rearm_zero() {
    let mut db = seed();
    put(
        &db,
        "loop:root",
        json!({"prompt":"probe","current_delay":0,"interval_seconds":0,"mode":"self_paced","paused_reason":"idle"}),
    );
    let change = act(&mut db, "loop.resume", json!({}));
    assert_eq!(
        change.result["control"]["loop"]["next_due_at"].as_f64(),
        Some(105.00)
    );
    assert!(change.result["dispatch"]["output"]
        .as_str()
        .unwrap()
        .contains("self-paced"));
}
#[test]
fn rearm_interval() {
    let mut db = seed();
    put(
        &db,
        "loop:root",
        json!({"prompt":"probe","current_delay":0,"interval_seconds":2,"mode":"self_paced","paused_reason":"idle"}),
    );
    let change = act(&mut db, "loop.resume", json!({}));
    assert_eq!(
        change.result["control"]["loop"]["next_due_at"].as_f64(),
        Some(102.00)
    );
    assert!(change.result["dispatch"]["output"]
        .as_str()
        .unwrap()
        .contains("self-paced"));
}
#[test]
fn rearm_long() {
    let mut db = seed();
    put(
        &db,
        "loop:root",
        json!({"prompt":"probe","current_delay":30,"interval_seconds":600,"mode":"self_paced","paused_reason":"idle"}),
    );
    let change = act(&mut db, "loop.resume", json!({}));
    assert_eq!(
        change.result["control"]["loop"]["next_due_at"].as_f64(),
        Some(105.00)
    );
    assert!(change.result["dispatch"]["output"]
        .as_str()
        .unwrap()
        .contains("self-paced"));
}
#[test]
fn rearm_limit() {
    let mut db = seed();
    put(
        &db,
        "loop:root",
        json!({"prompt":"probe","current_delay":5,"interval_seconds":10,"mode":"self_paced","paused_reason":"idle"}),
    );
    let change = act(&mut db, "loop.resume", json!({}));
    assert_eq!(
        change.result["control"]["loop"]["next_due_at"].as_f64(),
        Some(105.00)
    );
    assert!(change.result["dispatch"]["output"]
        .as_str()
        .unwrap()
        .contains("self-paced"));
}
#[test]
fn rearm_short() {
    let mut db = seed();
    put(
        &db,
        "loop:root",
        json!({"prompt":"probe","current_delay":1,"interval_seconds":300,"mode":"self_paced","paused_reason":"idle"}),
    );
    let change = act(&mut db, "loop.resume", json!({}));
    assert_eq!(
        change.result["control"]["loop"]["next_due_at"].as_f64(),
        Some(101.00)
    );
    assert!(change.result["dispatch"]["output"]
        .as_str()
        .unwrap()
        .contains("self-paced"));
}
#[test]
fn missing_all() {
    let mut db = database();
    for action in [
        "loop.pause",
        "loop.resume",
        "loop.stop",
        "heartbeat.pause",
        "heartbeat.resume",
        "heartbeat.clear",
    ] {
        let r = act(&mut db, action, json!({}));
        assert_eq!(r.effect, None);
        assert_eq!(r.result["control"]["revision"], "");
    }
    assert_eq!(db.total_changes(), 1);
}
#[test]
fn read_only() {
    let mut db = seed();
    db.execute_batch("PRAGMA query_only=ON").unwrap();
    let old = read_snapshot(&db, "root", 0.).unwrap();
    for name in ["loop.resume", "heartbeat.clear"] {
        assert!(apply_action(&mut db, "root", name, &json!({}), 100., |_| panic!()).is_err());
        assert_eq!(read_snapshot(&db, "root", 0.).unwrap(), old);
    }
}
