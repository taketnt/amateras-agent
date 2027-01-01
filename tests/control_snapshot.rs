use amateras_agent::tui_gateway::{
    contracts::registry::{lookup, Kind},
    methods_session_control::snapshot,
};
use serde_json::{json, Value};
fn view(rows: &[Value; 3], now: f64) -> Value {
    let raw = rows
        .each_ref()
        .map(|r| (!r.is_null()).then(|| r.to_string()));
    let v = snapshot(raw[0].as_deref(), raw[1].as_deref(), raw[2].as_deref(), now).unwrap();
    lookup(Kind::Event, "session.control.update")
        .unwrap()
        .check_input(&json!({"control":v}))
        .unwrap();
    v
}
fn all() -> [Value; 3] {
    [
        json!({"goal":"試験","created_at":1.25,"last_turn_at":2,"turns_used":2,"max_turns":10,
 "subgoals":["見積","発注"],"evidence":{"見積":["done","secret"]},
 "contract":{"verification":"  test  ","internal":"secret"},"gates":[{"command":"test","last_output_tail":"secret","frozen":{"secret":"secret"},"attempts":3,"last_exit_code":1}]}),
        json!({"prompt":"点検","created_at":3,"last_fired_at":4,"next_due_at":80,"route":{"chat_id":"secret"},"queued_turn":"secret"}),
        json!({"prompt":"確認","created_at":5,"last_fired_at":6,"interval_seconds":120,"fire_count":4}),
    ]
}
#[test]
fn empty() {
    assert_eq!(
        snapshot(None, None, None, 1.).unwrap(),
        json!({"goal":null,"loop":null,"heartbeat":null,"revision":"","updated_at":0})
    );
}
#[test]
fn empty_strings() {
    assert_eq!(
        snapshot(Some(""), Some(""), Some(""), 0.),
        snapshot(None, None, None, 0.)
    );
}
#[test]
fn digest_v1_unicode_and_exponents() {
    let beat = r#"{"prompt":"起動🌙","interval_seconds":60,"fire_count":2,"created_at":0.00001,"last_fired_at":1e16}"#;
    assert_eq!(
        snapshot(None, None, Some(beat), 0.).unwrap()["revision"],
        "6405110e6f4356027737684df66770941121a86893a80ccf73b93785ac7cbed5"
    )
}
#[test]
fn exposed_fields() {
    let v = view(&all(), 99.);
    assert!(!v.to_string().contains("secret"));
    assert_eq!(v["goal"]["contract"]["verification"], "test");
    assert_eq!(v["goal"]["subgoals"], json!(["✓ 見積", "○ 発注"]));
    assert_eq!(
        v["goal"]["gates"][0],
        json!({"command":"test","timeout_seconds":300,"max_retries":3,"attempts":3,"last_exit_code":1})
    );
    assert_eq!(v["updated_at"], 6.0);
    assert_eq!(v["goal"]["updated_at"], 2.0);
    assert_eq!(v["revision"].as_str().unwrap().len(), 64);
    assert_eq!(v, view(&all(), 1e8));
}
#[test]
fn no_evidence_no_prefix() {
    let mut r = all();
    r[0]["evidence"] = json!({});
    assert_eq!(view(&r, 1.)["goal"]["subgoals"], r[0]["subgoals"])
}
#[test]
fn cleared_times_remain() {
    let mut r = all();
    for row in &mut r {
        row["status"] = "cleared".into()
    }
    let v = view(&r, 0.);
    assert_eq!(v["revision"], "");
    assert_eq!(v["updated_at"], 6.0);
}
#[test]
fn ordered_barriers() {
    let mut r = all();
    r[0]["waiting_until"] = json!(100);
    r[0]["waiting_on_session"] = json!("child");
    r[0]["waiting_on_pid"] = json!(32);
    r[0]["waiting_reason"] = json!("完了待ち");
    let before = view(&r, 99.);
    assert_eq!(
        before["goal"]["wait_barrier"],
        json!({"type":"until","until_at":100.0,"reason":"完了待ち"})
    );
    assert_eq!(before, view(&r, 99.99));
    let edge = view(&r, 100.);
    assert_eq!(
        edge["goal"]["wait_barrier"],
        json!({"type":"session","target":"child","reason":"完了待ち"})
    );
    assert_ne!(edge["revision"], before["revision"]);
    r[0]["waiting_on_session"] = Value::Null;
    assert_eq!(
        view(&r, 101.)["goal"]["wait_barrier"],
        json!({"type":"pid","target":32,"reason":"完了待ち"})
    );
    r[0]["waiting_on_pid"] = Value::Null;
    assert_eq!(view(&r, 101.)["loop"]["deferred_by_goal"], true);
}
#[test]
fn nonfinite_clock() {
    for t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(snapshot(None, None, None, t).is_err())
    }
}
mod goal_row {
    use super::*;
    #[test]
    fn malformed_null() {
        assert_eq!(
            snapshot(Some("null"), None, None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_array() {
        assert_eq!(
            snapshot(Some("[]"), None, None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_number() {
        assert_eq!(
            snapshot(Some("42"), None, None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_bool() {
        assert_eq!(
            snapshot(Some("false"), None, None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_object() {
        assert_eq!(
            snapshot(Some("{"), None, None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_space() {
        assert_eq!(
            snapshot(Some(" "), None, None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_string() {
        assert_eq!(
            snapshot(Some("\"bad\""), None, None, 1.)
                .unwrap_err()
                .reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn active() {
        let mut rows = all();
        rows[0]["status"] = json!("active");
        let v = view(&rows, 1.);
        assert_eq!(v["goal"]["status"], json!("active"));
    }
    #[test]
    fn paused() {
        let mut rows = all();
        rows[0]["status"] = json!("paused");
        let v = view(&rows, 1.);
        assert_eq!(v["goal"]["status"], json!("paused"));
    }
    #[test]
    fn done() {
        let mut rows = all();
        rows[0]["status"] = json!("done");
        let v = view(&rows, 1.);
        assert_eq!(v["goal"]["status"], json!("done"));
    }
    #[test]
    fn cleared() {
        let mut rows = all();
        rows[0]["status"] = json!("cleared");
        let v = view(&rows, 1.);
        assert_eq!(v["goal"]["status"], json!(null));
    }
    #[test]
    fn latest_created_at() {
        let mut rows = all();
        rows[0]["created_at"] = json!(500);
        assert_eq!(view(&rows, 10.)["updated_at"], 500.0);
    }
    #[test]
    fn latest_last_turn_at() {
        let mut rows = all();
        rows[0]["last_turn_at"] = json!(500);
        assert_eq!(view(&rows, 10.)["updated_at"], 500.0);
    }
    #[test]
    fn hidden_round() {
        let mut rows = all();
        rows[0]["round"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_edited_round_key() {
        let mut rows = all();
        rows[0]["edited_round_key"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_resumed_at() {
        let mut rows = all();
        rows[0]["resumed_at"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_waiting_since() {
        let mut rows = all();
        rows[0]["waiting_since"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_blocker_since() {
        let mut rows = all();
        rows[0]["blocker_since"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_blocker_checks() {
        let mut rows = all();
        rows[0]["blocker_checks"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_next_blocker_check_at() {
        let mut rows = all();
        rows[0]["next_blocker_check_at"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_criteria_initialized() {
        let mut rows = all();
        rows[0]["criteria_initialized"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_consecutive_parse_failures() {
        let mut rows = all();
        rows[0]["consecutive_parse_failures"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_waiting_on_delegations() {
        let mut rows = all();
        rows[0]["waiting_on_delegations"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_internal() {
        let mut rows = all();
        rows[0]["internal"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn digest_goal() {
        let mut rows = all();
        rows[0]["goal"] = json!("別件");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_max_turns() {
        let mut rows = all();
        rows[0]["max_turns"] = json!(12);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_turns_used() {
        let mut rows = all();
        rows[0]["turns_used"] = json!(4);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_paused_reason() {
        let mut rows = all();
        rows[0]["paused_reason"] = json!("a");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_last_reason() {
        let mut rows = all();
        rows[0]["last_reason"] = json!("a");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_last_verdict() {
        let mut rows = all();
        rows[0]["last_verdict"] = json!("done");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_contract() {
        let mut rows = all();
        rows[0]["contract"] = json!({"outcome":"a"});
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_subgoals() {
        let mut rows = all();
        rows[0]["subgoals"] = json!(["b"]);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_gates() {
        let mut rows = all();
        rows[0]["gates"] = json!([]);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_waiting_until() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(60);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_waiting_on_session() {
        let mut rows = all();
        rows[0]["waiting_on_session"] = json!("child");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_waiting_on_pid() {
        let mut rows = all();
        rows[0]["waiting_on_pid"] = json!(21);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
}
mod loop_row {
    use super::*;
    #[test]
    fn malformed_null() {
        assert_eq!(
            snapshot(None, Some("null"), None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_array() {
        assert_eq!(
            snapshot(None, Some("[]"), None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_number() {
        assert_eq!(
            snapshot(None, Some("42"), None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_bool() {
        assert_eq!(
            snapshot(None, Some("false"), None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_object() {
        assert_eq!(
            snapshot(None, Some("{"), None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_space() {
        assert_eq!(
            snapshot(None, Some(" "), None, 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_string() {
        assert_eq!(
            snapshot(None, Some("\"bad\""), None, 1.)
                .unwrap_err()
                .reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn active() {
        let mut rows = all();
        rows[1]["status"] = json!("active");
        let v = view(&rows, 1.);
        assert_eq!(v["loop"]["status"], json!("active"));
    }
    #[test]
    fn paused() {
        let mut rows = all();
        rows[1]["status"] = json!("paused");
        let v = view(&rows, 1.);
        assert_eq!(v["loop"]["status"], json!("paused"));
    }
    #[test]
    fn done() {
        let mut rows = all();
        rows[1]["status"] = json!("done");
        let v = view(&rows, 1.);
        assert_eq!(v["loop"]["status"], json!("done"));
    }
    #[test]
    fn cleared() {
        let mut rows = all();
        rows[1]["status"] = json!("cleared");
        let v = view(&rows, 1.);
        assert_eq!(v["loop"]["status"], json!(null));
    }
    #[test]
    fn latest_created_at() {
        let mut rows = all();
        rows[1]["created_at"] = json!(500);
        assert_eq!(view(&rows, 10.)["updated_at"], 500.0);
    }
    #[test]
    fn latest_last_fired_at() {
        let mut rows = all();
        rows[1]["last_fired_at"] = json!(500);
        assert_eq!(view(&rows, 10.)["updated_at"], 500.0);
    }
    #[test]
    fn hidden_route() {
        let mut rows = all();
        rows[1]["route"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_quiet() {
        let mut rows = all();
        rows[1]["quiet"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_last_response_digest() {
        let mut rows = all();
        rows[1]["last_response_digest"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_queued_turn() {
        let mut rows = all();
        rows[1]["queued_turn"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_private() {
        let mut rows = all();
        rows[1]["private"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn digest_prompt() {
        let mut rows = all();
        rows[1]["prompt"] = json!("別件");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_mode() {
        let mut rows = all();
        rows[1]["mode"] = json!("self_paced");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_interval_seconds() {
        let mut rows = all();
        rows[1]["interval_seconds"] = json!(6);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_current_delay() {
        let mut rows = all();
        rows[1]["current_delay"] = json!(4);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_times() {
        let mut rows = all();
        rows[1]["times"] = json!(5);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_until() {
        let mut rows = all();
        rows[1]["until"] = json!("ok");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_max_ticks() {
        let mut rows = all();
        rows[1]["max_ticks"] = json!(30);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_ticks_fired() {
        let mut rows = all();
        rows[1]["ticks_fired"] = json!(2);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_next_due_at() {
        let mut rows = all();
        rows[1]["next_due_at"] = json!(4);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_awaiting_response() {
        let mut rows = all();
        rows[1]["awaiting_response"] = json!(true);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_paused_reason() {
        let mut rows = all();
        rows[1]["paused_reason"] = json!("busy");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_last_stop_reason() {
        let mut rows = all();
        rows[1]["last_stop_reason"] = json!("stop");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
}
mod heartbeat_row {
    use super::*;
    #[test]
    fn malformed_null() {
        assert_eq!(
            snapshot(None, None, Some("null"), 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_array() {
        assert_eq!(
            snapshot(None, None, Some("[]"), 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_number() {
        assert_eq!(
            snapshot(None, None, Some("42"), 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_bool() {
        assert_eq!(
            snapshot(None, None, Some("false"), 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_object() {
        assert_eq!(
            snapshot(None, None, Some("{"), 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_space() {
        assert_eq!(
            snapshot(None, None, Some(" "), 1.).unwrap_err().reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn malformed_string() {
        assert_eq!(
            snapshot(None, None, Some("\"bad\""), 1.)
                .unwrap_err()
                .reason,
            "storage_unavailable"
        );
    }
    #[test]
    fn active() {
        let mut rows = all();
        rows[2]["status"] = json!("active");
        let v = view(&rows, 1.);
        assert_eq!(v["heartbeat"]["status"], json!("active"));
    }
    #[test]
    fn paused() {
        let mut rows = all();
        rows[2]["status"] = json!("paused");
        let v = view(&rows, 1.);
        assert_eq!(v["heartbeat"]["status"], json!("paused"));
    }
    #[test]
    fn done() {
        let mut rows = all();
        rows[2]["status"] = json!("done");
        let v = view(&rows, 1.);
        assert_eq!(v["heartbeat"]["status"], json!("done"));
    }
    #[test]
    fn cleared() {
        let mut rows = all();
        rows[2]["status"] = json!("cleared");
        let v = view(&rows, 1.);
        assert_eq!(v["heartbeat"]["status"], json!(null));
    }
    #[test]
    fn latest_created_at() {
        let mut rows = all();
        rows[2]["created_at"] = json!(500);
        assert_eq!(view(&rows, 10.)["updated_at"], 500.0);
    }
    #[test]
    fn latest_last_fired_at() {
        let mut rows = all();
        rows[2]["last_fired_at"] = json!(500);
        assert_eq!(view(&rows, 10.)["updated_at"], 500.0);
    }
    #[test]
    fn hidden_route() {
        let mut rows = all();
        rows[2]["route"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_watch() {
        let mut rows = all();
        rows[2]["watch"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn hidden_private() {
        let mut rows = all();
        rows[2]["private"] = json!(42);
        assert_eq!(view(&rows, 1.), view(&all(), 1.));
    }
    #[test]
    fn digest_prompt() {
        let mut rows = all();
        rows[2]["prompt"] = json!("別件");
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_interval_seconds() {
        let mut rows = all();
        rows[2]["interval_seconds"] = json!(6);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
    #[test]
    fn digest_fire_count() {
        let mut rows = all();
        rows[2]["fire_count"] = json!(7);
        assert_ne!(view(&rows, 1.)["revision"], view(&all(), 1.)["revision"]);
    }
}
mod goal_active {
    use super::*;
    #[test]
    fn loop_active_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_active_free() {
        let mut rows = all();

        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(true));
    }
    #[test]
    fn loop_paused_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_free() {
        let mut rows = all();

        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_free() {
        let mut rows = all();

        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_cleared_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_cleared_free() {
        let mut rows = all();

        rows[0]["status"] = json!("active");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("active");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_free() {
        let mut rows = all();

        rows[0]["status"] = json!("active");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
}
mod goal_paused {
    use super::*;
    #[test]
    fn loop_active_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_active_free() {
        let mut rows = all();

        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_free() {
        let mut rows = all();

        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_free() {
        let mut rows = all();

        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_cleared_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_cleared_free() {
        let mut rows = all();

        rows[0]["status"] = json!("paused");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("paused");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_free() {
        let mut rows = all();

        rows[0]["status"] = json!("paused");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
}
mod goal_done {
    use super::*;
    #[test]
    fn loop_active_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_active_free() {
        let mut rows = all();

        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_free() {
        let mut rows = all();

        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_free() {
        let mut rows = all();

        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_cleared_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_cleared_free() {
        let mut rows = all();

        rows[0]["status"] = json!("done");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("done");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_free() {
        let mut rows = all();

        rows[0]["status"] = json!("done");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
}
mod goal_cleared {
    use super::*;
    #[test]
    fn loop_active_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_active_free() {
        let mut rows = all();

        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_free() {
        let mut rows = all();

        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_free() {
        let mut rows = all();

        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_cleared_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_cleared_free() {
        let mut rows = all();

        rows[0]["status"] = json!("cleared");
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0]["status"] = json!("cleared");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_free() {
        let mut rows = all();

        rows[0]["status"] = json!("cleared");
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
}
mod goal_absent {
    use super::*;
    #[test]
    fn loop_active_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0] = Value::Null;
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_active_free() {
        let mut rows = all();

        rows[0] = Value::Null;
        rows[1]["status"] = json!("active");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0] = Value::Null;
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_paused_free() {
        let mut rows = all();

        rows[0] = Value::Null;
        rows[1]["status"] = json!("paused");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0] = Value::Null;
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_done_free() {
        let mut rows = all();

        rows[0] = Value::Null;
        rows[1]["status"] = json!("done");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(false));
    }
    #[test]
    fn loop_cleared_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0] = Value::Null;
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_cleared_free() {
        let mut rows = all();

        rows[0] = Value::Null;
        rows[1]["status"] = json!("cleared");
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_waiting() {
        let mut rows = all();
        rows[0]["waiting_until"] = json!(30);
        rows[0] = Value::Null;
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
    #[test]
    fn loop_absent_free() {
        let mut rows = all();

        rows[0] = Value::Null;
        rows[1] = Value::Null;
        assert_eq!(view(&rows, 10.)["loop"]["deferred_by_goal"], json!(null));
    }
}
#[test]
fn verdict_needs_user() {
    let mut rows = all();
    rows[0]["last_verdict"] = json!("needs_user");
    assert_eq!(view(&rows, 0.)["goal"]["last_verdict"], "blocked");
}
#[test]
fn verdict_needs_external() {
    let mut rows = all();
    rows[0]["last_verdict"] = json!("needs_external");
    assert_eq!(view(&rows, 0.)["goal"]["last_verdict"], "blocked");
}
#[test]
fn verdict_done() {
    let mut rows = all();
    rows[0]["last_verdict"] = json!("done");
    assert_eq!(view(&rows, 0.)["goal"]["last_verdict"], "done");
}
#[test]
fn verdict_blocked() {
    let mut rows = all();
    rows[0]["last_verdict"] = json!("blocked");
    assert_eq!(view(&rows, 0.)["goal"]["last_verdict"], "blocked");
}
#[test]
fn verdict_wait() {
    let mut rows = all();
    rows[0]["last_verdict"] = json!("wait");
    assert_eq!(view(&rows, 0.)["goal"]["last_verdict"], "wait");
}
#[test]
fn verdict_continue() {
    let mut rows = all();
    rows[0]["last_verdict"] = json!("continue");
    assert_eq!(view(&rows, 0.)["goal"]["last_verdict"], "continue");
}
