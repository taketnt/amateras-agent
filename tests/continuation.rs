use amateras_agent::session_rules::{
    safe_continuation::{evaluate_safe_continuation as check, Fences},
    tool_outcomes::{
        is_interrupted_tool_result as interrupted, is_unfinished_tool_result as unfinished,
    },
};
use serde_json::{json, Value};

fn clear() -> Fences {
    Fences {
        has_unverified_hold: Some(false),
        user_stopped: Some(false),
        pending_wait: Some(false),
        followup_started: Some(false),
    }
}
fn turn() -> Vec<Value> {
    vec![
        json!({"role":"user","content":"go"}),
        json!({"role":"assistant","tool_calls":[{"id":"a"}]}),
        json!({"role":"tool","tool_call_id":"a","content":"ok"}),
    ]
}

#[test]
fn interruption_and_successful_quotes() {
    for marker in [
        "[Command interrupted]",
        "[EXECUTION INTERRUPTED by user]",
        "[Command interrupted - Modal ...]",
    ] {
        assert!(interrupted(&json!(marker)));
        for code in [0, 130] {
            let content = json!({"exit_code":code,"output":format!("log\n{marker}\n")}).to_string();
            assert_eq!(interrupted(&json!(content)), code != 0);
            assert_eq!(unfinished(&json!({"content":content})), code != 0);
        }
    }
    assert!(!interrupted(&json!("[Command interrupted]\ncontinued")));
    assert!(!unfinished(&json!({"content":"[Command interruptedly]"})));
    assert!(!unfinished(
        &json!({"content":"{\"status\":\"error\",\"exit_code\":1}"})
    ));
}
#[test]
fn incomplete_envelopes_and_wrappers() {
    for envelope in [
        json!({"exit_code":124}),
        json!({"status":"timeout"}),
        json!({"status":"interrupted"}),
        json!({"status":"cancelled"}),
        json!({"code":"transport_outcome_unknown"}),
        json!({"code":"timeout_outcome_unknown"}),
        json!({"outcome_uncertain":true}),
        json!({"outcome":"timed_out"}),
        json!({"outcome":"cancelled"}),
        json!({"error":"MCP call failed: TimeoutError: expired"}),
        json!({"error":"MCP call interrupted: user sent a new message"}),
        json!({"error":"MCP call failed: RuntimeError: MCP process was aborted by a session teardown; lost"}),
    ] {
        let text = format!("wrapper\n{envelope:#}\nfooter");
        assert!(
            unfinished(&json!({"content":[{"type":"text","text":text}]})),
            "{envelope}"
        );
        assert!(unfinished(&json!({"content":format!("{envelope} extra")})));
    }
    assert!(unfinished(&json!({"content":null})));
    assert!(unfinished(
        &json!({"content":"ok","effect_disposition":"unknown"})
    ));
    for s in [
        "[Tool execution skipped — stopped]",
        "[Command timed out after 3s]",
        "[Tool execution cancelled]",
        "[cut 10 chars. Full output could not be saved to sandbox.]",
        "<persisted-output>\nPreview (first 9 chars):\n{\"status\"",
    ] {
        assert!(unfinished(&json!({"content":s})), "{s}");
    }
}
#[test]
fn spill_counts_characters() {
    let body = "<tool-result-metadata>\n{\"exit_code\":1,\"text_field\":\"output\"}\n文字";
    for extra in ["", "..."] {
        let s = format!(
            "<persisted-output>\nPreview (first {} chars):\n{body}{extra}\n</persisted-output>",
            body.chars().count()
        );
        assert_eq!(unfinished(&json!({"content":s})), !extra.is_empty())
    }
}
#[test]
fn fence_precedence_and_unknowns() {
    let rows = turn();
    assert_eq!(check(&rows, Fences::default()).reason, "fence_unreadable");
    let mut f = Fences {
        user_stopped: Some(true),
        ..Default::default()
    };
    assert_eq!(check(&rows, f).reason, "user_stopped");
    f.has_unverified_hold = Some(true);
    assert_eq!(check(&rows, f).reason, "unverified_worker_hold");
    assert_eq!(
        check(
            &rows,
            Fences {
                pending_wait: Some(true),
                ..clear()
            }
        )
        .reason,
        "pending_wait"
    );
    assert_eq!(
        check(
            &rows,
            Fences {
                followup_started: Some(true),
                ..clear()
            }
        )
        .reason,
        "followup_already_started"
    );
}
#[test]
fn stored_turn_before_repair() {
    let mut rows = turn();
    assert_eq!(check(&rows[..1], clear()).reason, "no_verified_tool_result");
    assert_eq!(check(&rows[..2], clear()).reason, "unanswered_tool_call");
    rows.push(json!({"role":"user","display_kind":"process_complete"}));
    assert!(check(&rows, clear()).eligible());
    rows.push(json!({"role":"assistant","tool_calls":[{"call_id":"b"}]}));
    rows.push(json!({"role":"tool","tool_call_id":"b","content":"done"}));
    assert_eq!(check(&rows, clear()).completed_tool_call_ids, ["a", "b"]);
    rows[4]["tool_calls"][0]["call_id"] = json!("a");
    assert_eq!(check(&rows, clear()).reason, "unidentified_tool_call");
    rows[1]["tool_calls"] = json!([{"id":"a"},{"id":"b"}]);
    assert_eq!(check(&rows, clear()).reason, "parallel_tool_round");
}
#[test]
fn stop_incomplete_or_unmatched() {
    let mut rows = turn();
    rows[2]["content"] = json!("[Command interrupted]");
    assert_eq!(check(&rows, clear()).reason, "unverified_tool_result");
    rows[2]["tool_call_id"] = json!("other");
    assert_eq!(check(&rows, clear()).reason, "unmatched_tool_result");
    rows[1]["finish_reason"] = json!("interrupted");
    assert_eq!(check(&rows, clear()).reason, "user_stopped");
}

#[test]
fn sortable_partial_history_still_cannot_resume() {
    use amateras_agent::session_rules::tool_result_order::order_tool_results_by_call;
    let mut rows = vec![
        json!({"role":"user","content":"start"}),
        json!({"role":"assistant","tool_calls":[{"id":"a"},{"id":"b"},{"id":"c"}]}),
        json!({"role":"tool","tool_call_id":"c","content":"done"}),
        json!({"role":"tool","tool_call_id":"a","content":"done"}),
    ];
    assert_eq!(check(&rows, clear()).reason, "parallel_tool_round");
    assert_eq!(order_tool_results_by_call(&mut rows), 1);
    assert_eq!(check(&rows, clear()).reason, "parallel_tool_round");
}
