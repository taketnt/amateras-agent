use amateras_agent::hermes_cli::web_routers::cron::{output_preview, reconcile, scheduler_owned};
use serde_json::{json, Value};
fn session(execution: &str, start: f64, end: f64) -> Value {
    json!({"id":format!("session-{execution}"),"started_at":start,"last_active":end,"ended_at":end,"cron_execution_id":execution,"title":"chat","input_tokens":21})
}
fn doc(at: f64) -> Value {
    json!({"id":format!("doc-{at}"),"started_at":at,"title":"result","preview":"body"})
}
fn attempt(key: &str, start: f64, end: f64, status: &str) -> Value {
    json!({"id":key,"claimed_at":start,"finished_at":end,"status":status,"error":"reason"})
}
fn run(s: Vec<Value>, d: Vec<Value>, a: &[Value]) -> Vec<Value> {
    reconcile("job", s, d, a, 100)
}
mod outcomes {
    use super::*;
    #[test]
    fn empty() {
        assert!(run(vec![], vec![], &[]).is_empty())
    }
    #[test]
    fn exact() {
        let v = run(
            vec![session("a", 10., 12.)],
            vec![doc(12.)],
            &[attempt("a", 9., 13., "completed")],
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["id"], "session-a");
        assert_eq!(v[0]["execution_outcome"], json!({"status":"completed"}));
        assert_eq!(v[0]["input_tokens"], 21)
    }
    #[test]
    fn delivery() {
        let mut a = attempt("a", 1., 2., "failed");
        a["delivery_outcome"] = "failed".into();
        let v = run(vec![session("a", 1., 2.)], vec![], &[a]);
        assert_eq!(
            v[0]["execution_outcome"],
            json!({"status":"failed","delivery_outcome":"failed"})
        );
        assert_eq!(v[0]["title"], "chat")
    }
    #[test]
    fn cancelled() {
        let v = run(
            vec![session("a", 1., 2.)],
            vec![],
            &[attempt("a", 1., 2., "cancelled")],
        );
        assert_eq!(v[0]["title"], "CANCELLED · reason")
    }
    #[test]
    fn cancelled_without_reason() {
        let mut a = attempt("a", 1., 2., "cancelled");
        a["error"] = Value::Null;
        let v = run(vec![session("a", 1., 2.)], vec![], &[a]);
        assert_eq!(v[0]["title"], "CANCELLED · chat")
    }
    #[test]
    fn no_legacy_verdict() {
        let v = run(
            vec![session("", 1., 90.)],
            vec![],
            &[attempt("a", 1., 2., "cancelled")],
        );
        assert_eq!(v.len(), 1);
        assert!(v[0].get("execution_outcome").is_none())
    }
    #[test]
    fn different_execution() {
        let v = run(
            vec![session("x", 1., 2.)],
            vec![],
            &[attempt("y", 1., 2., "failed")],
        );
        assert_eq!(v.len(), 2);
        assert!(v[1].get("execution_outcome").is_none());
        assert_eq!(v[0]["title"], "FAILED · reason")
    }
    #[test]
    fn exact_not_time() {
        let v = run(
            vec![session("a", 10., 20.)],
            vec![],
            &[attempt("a", 800., 900., "completed")],
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["execution_outcome"]["status"], "completed")
    }
    #[test]
    fn unknown() {
        for state in ["unknown", "claimed", "running", ""] {
            let v = run(
                vec![session("a", 10., 20.)],
                vec![],
                &[attempt("a", 10., 20., state)],
            );
            assert!(v[0].get("execution_outcome").is_none());
            assert!(run(vec![], vec![], &[attempt("b", 10., 20., state)]).is_empty())
        }
    }
    #[test]
    fn missing_document() {
        let v = run(vec![], vec![], &[attempt("a", 1., 2., "missed")]);
        assert_eq!(v[0]["id"], "cron_output:job:exec:0");
        assert_eq!(v[0]["started_at"], 2.);
        assert_eq!(v[0]["title"], "MISSED · reason");
        assert_eq!(v[0]["preview"], "reason")
    }
    #[test]
    fn no_finish() {
        let mut a = attempt("a", 4., 9., "failed");
        a["finished_at"] = Value::Null;
        assert_eq!(run(vec![], vec![], &[a])[0]["started_at"], 4.)
    }
    #[test]
    fn metadata() {
        let v = run(vec![], vec![], &[attempt("a", 4., 9., "completed")]);
        let row = &v[0];
        assert_eq!(row["source"], "cron_output");
        assert_eq!(row["title"], "COMPLETED · Script-only run");
        for key in [
            "input_tokens",
            "output_tokens",
            "message_count",
            "tool_call_count",
        ] {
            assert_eq!(row[key], 0)
        }
        for key in ["archived", "is_active"] {
            assert_eq!(row[key], false)
        }
        for key in ["model", "cwd"] {
            assert!(row[key].is_null())
        }
    }
    #[test]
    fn no_error() {
        let mut a = attempt("a", 1., 2., "failed");
        a["error"] = "  ".into();
        let v = run(vec![], vec![], &[a]);
        assert_eq!(v[0]["title"], "FAILED · Script-only run");
        assert!(v[0]["preview"].is_null())
    }
    #[test]
    fn changing_modes() {
        let v = run(
            vec![session("agent", 1000., 1001.)],
            vec![doc(8.), doc(1001.), doc(2000.)],
            &[
                attempt("agent", 999., 1002., "completed"),
                attempt("before", 7., 9., "failed"),
                attempt("after", 1900., 2001., "completed"),
            ],
        );
        assert_eq!(v.len(), 3);
        assert_eq!(v[0]["title"], "COMPLETED · result");
        assert_eq!(v[1]["id"], "session-agent");
        assert_eq!(v[2]["title"], "FAILED · reason")
    }
}
mod pairing {
    use super::*;
    #[test]
    fn plain() {
        assert_eq!(run(vec![], vec![doc(7.)], &[]), vec![doc(7.)])
    }
    #[test]
    fn fractional_claim() {
        let v = run(
            vec![],
            vec![doc(7.)],
            &[attempt("a", 7.99, 8., "completed")],
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["title"], "COMPLETED · result")
    }
    #[test]
    fn too_early() {
        let v = run(vec![], vec![doc(6.)], &[attempt("a", 7., 8., "completed")]);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1]["title"], "result")
    }
    #[test]
    fn grace_boundary() {
        assert_eq!(
            run(
                vec![],
                vec![doc(308.)],
                &[attempt("a", 7., 8., "completed")]
            )
            .len(),
            1
        )
    }
    #[test]
    fn outside_grace() {
        assert_eq!(
            run(
                vec![],
                vec![doc(308.1)],
                &[attempt("a", 7., 8., "completed")]
            )
            .len(),
            2
        )
    }
    #[test]
    fn long_session() {
        assert_eq!(
            run(vec![session("a", 1., 9999.)], vec![doc(9998.)], &[]).len(),
            1
        )
    }
    #[test]
    fn unclosed() {
        let mut s = session("a", 1., 9999.);
        s["ended_at"] = Value::Null;
        assert_eq!(run(vec![s], vec![doc(9998.)], &[]).len(), 1)
    }
    #[test]
    fn early_session_window() {
        assert_eq!(
            run(vec![session("a", 500., 600.)], vec![doc(200.)], &[]).len(),
            1
        )
    }
    #[test]
    fn before_session() {
        assert_eq!(
            run(vec![session("a", 500., 600.)], vec![doc(199.)], &[]).len(),
            2
        )
    }
    #[test]
    fn after_session() {
        assert_eq!(
            run(vec![session("a", 500., 600.)], vec![doc(901.)], &[]).len(),
            2
        )
    }
    #[test]
    fn own_session_overlaps() {
        let v = run(
            vec![session("a", 10., 50.)],
            vec![doc(30.)],
            &[
                attempt("a", 8., 51., "completed"),
                attempt("b", 20., 60., "failed"),
            ],
        );
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["id"], "cron_output:job:exec:1")
    }
    #[test]
    fn closed_before_doc() {
        let v = run(
            vec![session("a", 10., 20.)],
            vec![doc(30.)],
            &[
                attempt("a", 9., 21., "completed"),
                attempt("b", 1., 31., "failed"),
            ],
        );
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["id"], "doc-30");
        assert_eq!(v[0]["title"], "FAILED · reason")
    }
    #[test]
    fn latest_claim_wins() {
        let v = run(
            vec![],
            vec![doc(30.)],
            &[
                attempt("a", 5., 40., "failed"),
                attempt("b", 20., 50., "completed"),
            ],
        );
        assert_eq!(v[1]["title"], "COMPLETED · result")
    }
    #[test]
    fn one_per_attempt() {
        let v = run(
            vec![],
            vec![doc(11.), doc(13.)],
            &[attempt("a", 9., 14., "completed")],
        );
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["title"], "COMPLETED · result");
        assert_eq!(v[1]["title"], "result")
    }
    #[test]
    fn adjacent_fires() {
        let v = run(
            vec![],
            vec![doc(100.), doc(102.)],
            &[
                attempt("a", 99., 101., "completed"),
                attempt("b", 102., 103., "failed"),
            ],
        );
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["title"], "FAILED · reason");
        assert_eq!(v[1]["title"], "COMPLETED · result")
    }
    #[test]
    fn legacy_merges() {
        let v = run(
            vec![session("", 10., 20.)],
            vec![doc(20.)],
            &[attempt("y", 9., 21., "completed")],
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["title"], "chat")
    }
    #[test]
    fn preserve_real_sessions() {
        assert_eq!(
            run(
                vec![session("a", 1., 2.), session("b", 1., 2.)],
                vec![doc(2.)],
                &[]
            )
            .len(),
            2
        )
    }
    #[test]
    fn sorted_limit() {
        let v = reconcile(
            "job",
            vec![session("x", 1., 10.)],
            vec![doc(2000.), doc(5000.)],
            &[],
            2,
        );
        assert_eq!(v, vec![doc(5000.), doc(2000.)])
    }
    #[test]
    fn iso_time() {
        let v = run(
            vec![],
            vec![doc(10.)],
            &[
                json!({"claimed_at":"1970-01-01T00:00:10Z","finished_at":"1970-01-01T00:00:11Z","status":"completed"}),
            ],
        );
        assert_eq!(v.len(), 1)
    }
}
mod ownership {
    use super::*;
    fn owned(s: Value) -> bool {
        scheduler_owned(&s, Some(&json!({"id":"run","claimed_at":100.})))
    }
    #[test]
    fn none() {
        assert!(!scheduler_owned(&json!({}), None))
    }
    #[test]
    fn exact() {
        assert!(owned(json!({"cron_execution_id":"run","started_at":1.})))
    }
    #[test]
    fn mismatch() {
        assert!(!owned(json!({"cron_execution_id":"old","started_at":101.})))
    }
    #[test]
    fn closed() {
        assert!(!owned(session("run", 101., 200.)))
    }
    #[test]
    fn legacy() {
        assert!(owned(json!({"started_at":101})))
    }
    #[test]
    fn grace() {
        assert!(owned(json!({"started_at":95.})))
    }
    #[test]
    fn old() {
        assert!(!owned(json!({"started_at":94.99})))
    }
    #[test]
    fn malformed() {
        assert!(!scheduler_owned(
            &json!({"started_at":120}),
            Some(&json!({"claimed_at":"bad"}))
        ))
    }
}
mod previews {
    use super::*;
    #[test]
    fn bom() {
        assert_eq!(output_preview("\u{feff} result"), "result")
    }
    #[test]
    fn lines() {
        assert_eq!(
            output_preview("  first\nsecond \t  third"),
            "first second third"
        )
    }
    #[test]
    fn empty() {
        assert_eq!(output_preview(" \r\n"), "")
    }
    #[test]
    fn exact() {
        assert_eq!(output_preview(&"a".repeat(180)), "a".repeat(180))
    }
    #[test]
    fn truncate() {
        assert_eq!(
            output_preview(&"文".repeat(181)),
            format!("{}…", "文".repeat(179))
        )
    }
    #[test]
    fn trim() {
        assert_eq!(
            output_preview(&format!("{} abc", "a".repeat(178))),
            format!("{}…", "a".repeat(178))
        )
    }
}
