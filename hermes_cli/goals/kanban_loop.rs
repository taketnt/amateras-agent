//! Explicit worker and evaluator. No implicit model selection or external calls.
use super::{
    manager::{Judgment, DEFAULT_MAX_TURNS},
    progress::truncate,
};
use serde_json::{json, Value};
pub const KANBAN_GOAL_CONTINUATION_TEMPLATE:&str="[Continuing toward this kanban task — judge says it is not done yet]\nReason: {reason}\n\nTake the next concrete step toward completing the task. When the work is genuinely finished, call kanban_complete with a summary. If it is a code change that needs same-card review before counting as done, call kanban_request_review with a summary instead. If you are blocked and need human input, call kanban_block with a reason. Do not stop without calling one of them.";
pub const KANBAN_GOAL_FINALIZE_TEMPLATE:&str="[The work looks complete, but the task is still open]\nReason: {reason}\n\nIf the task is genuinely done, call kanban_complete now with a short summary of what you did. If it is a code change awaiting same-card review, call kanban_request_review with that summary instead. If something still blocks completion, call kanban_block with the reason instead.";
pub trait Worker {
    fn status(&mut self, task_id: &str) -> Result<String, String>;
    fn judge(&mut self, task_id: &str, goal: &str, report: &str) -> Result<Judgment, String>;
    fn run_turn(&mut self, task_id: &str, prompt: &str) -> Result<Value, String>;
    fn block(&mut self, task_id: &str, message: &str) -> Result<(), String>;
    fn log(&mut self, _message: &str) {}
}
fn block(w: &mut impl Worker, id: &str, message: &str) {
    if w.block(id, message).is_err() {
        w.log("kanban goal loop: block_fn failed")
    }
}
pub fn run_kanban_goal_loop(
    w: &mut impl Worker,
    id: &str,
    goal: &str,
    max_turns: i64,
    first_response: &str,
) -> Value {
    let budget = if max_turns < 1 {
        DEFAULT_MAX_TURNS
    } else {
        max_turns
    };
    let mut report = first_response.to_owned();
    let mut turns = 1;
    let mut nudged = false;
    loop {
        let result = |outcome: &str, reason: &str| json!({"outcome":outcome,"reason":reason,"turns_used":turns});
        let Ok(status) = w.status(id) else {
            return result("stopped", "status check failed");
        };
        match status.as_str() {
            "done" => return result("completed_by_worker", "worker completed the task"),
            "blocked" => return result("blocked_by_worker", "worker blocked the task"),
            "review" => return result("review_requested_by_worker", "worker requested review"),
            "changes_requested" => {
                return result(
                    "changes_requested_by_reviewer",
                    "reviewer requested changes",
                )
            }
            "running" | "ready" => {}
            _ => return result("stopped", &format!("status={status}")),
        }
        let Ok(j) = w.judge(id, goal, &report) else {
            return result("stopped", "judge transport failure");
        };
        let reason = &j.reason;
        let verdict = if j.verdict == "wait" {
            "continue"
        } else {
            &j.verdict
        };
        w.log(&format!(
            "kanban goal loop: turn {turns}/{budget} verdict={verdict} reason={}",
            truncate(reason, 120)
        ));
        if j.blocked() {
            block(
                w,
                id,
                &format!("Goal-mode judge ruled the goal unachievable: {reason}"),
            );
            return result(
                "blocked_unachievable",
                &format!("judge verdict blocked: {reason}"),
            );
        }
        let template = if verdict == "done" {
            if nudged {
                block(w,id,&format!("Goal-mode worker's output looked complete but it never called kanban_complete after a finalize nudge ({reason})."));
                return result("blocked_budget", "judged done, never finalized");
            }
            nudged = true;
            KANBAN_GOAL_FINALIZE_TEMPLATE
        } else {
            KANBAN_GOAL_CONTINUATION_TEMPLATE
        };
        if turns >= budget {
            block(w,id,&format!("Goal-mode worker exhausted its turn budget ({turns}/{budget}) without completing the task. Last judge verdict: {}",truncate(reason,300)));
            return result("blocked_budget", "turn budget exhausted");
        }
        let prompt = template.replace("{reason}", &truncate(reason, 400));
        let response = match w.run_turn(id, &prompt) {
            Ok(v) => v,
            Err(kind) => return result("stopped", &format!("run_turn error: {kind}")),
        };
        if response["failed"] == true {
            return result(
                "stopped",
                &format!(
                    "worker failed: {}",
                    response["failure_reason"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("unknown")
                ),
            );
        }
        report = response
            .as_str()
            .or_else(|| response["response"].as_str())
            .unwrap_or_default()
            .into();
        turns += 1;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        turns: usize,
        blocked: bool,
    }
    impl Worker for Fake {
        fn status(&mut self, _: &str) -> Result<String, String> {
            Ok("running".into())
        }
        fn judge(&mut self, _: &str, _: &str, _: &str) -> Result<Judgment, String> {
            Ok(super::super::manager::parse_judge_response(
                r#"{"done":true}"#,
            ))
        }
        fn run_turn(&mut self, _: &str, p: &str) -> Result<Value, String> {
            assert!(p.contains("kanban_complete"));
            self.turns += 1;
            Ok(json!("finished"))
        }
        fn block(&mut self, _: &str, _: &str) -> Result<(), String> {
            self.blocked = true;
            Ok(())
        }
    }
    #[test]
    fn done_is_not_card_completion() {
        let mut w = Fake::default();
        let r = run_kanban_goal_loop(&mut w, "card", "work", 4, "done");
        assert_eq!(r["turns_used"], 2);
        assert_eq!(r["outcome"], "blocked_budget");
        assert!(w.blocked);
        assert_eq!(w.turns, 1);
    }
}
