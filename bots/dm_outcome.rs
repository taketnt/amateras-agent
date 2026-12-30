use serde_json::Value;
pub fn outcome_line(to: &str, entry: &Value) -> String {
    let why = entry["error"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| entry["detail"].as_str())
        .unwrap_or("")
        .trim()
        .trim_end_matches('.');
    match entry["status"].as_str().unwrap_or(""){
        "settled" if crate::native::json_truthy(&entry["reply"])=>format!("{to} answered."),
        "settled"=>format!("{to} finished its turn without replying."),
        "cancelled"=>format!("{to} never answered: the request was cancelled."),
        "queued"|"claimed"|"pending"=>{
            let state=match entry["target_state"].as_str().unwrap_or(""){
                "unreachable"=>"its gateway is not reachable","waiting_approval"=>"it is waiting for its own user to approve a command",
                "waiting_clarify"=>"it is waiting for its own user to answer a question","paused"=>"it is not starting new turns (restarting or updating)",
                "working"=>"its turn is still running",_=>"it has not finished"
            };
            format!("{to} never answered within the wait: {state}. The request is still on their side and its answer will NOT wake you; tell your user, do not resend.")
        },
        "ambiguous"=>format!("{to} never answered: whether it received the request is unknown ({why}). It may still run once their gateway is back; do not resend."),
        _=>{
            let hint=if why.contains("NOT sent")||why.contains("safe to resend"){"Nothing reached them; you may resend."}else{"Do not resend blindly."};
            format!("{to} never answered: {}. {hint}",if why.is_empty(){"the delivery failed"}else{why})
        }
    }
}
pub fn combined_summary(entries: &[Value]) -> String {
    let mut lines: Vec<_> = entries
        .iter()
        .map(|e| {
            outcome_line(
                e["to"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("a teammate"),
                e,
            )
        })
        .collect();
    lines.sort_by_key(|s| s.contains(" never answered"));
    lines.join(" ")
}

#[test]
fn summary_orders_completed_first_and_keeps_resend_advice() {
    use serde_json::json;
    let entries = [
        json!({"status":"failed","detail":"NOT sent..."}),
        json!({"to":"A","status":"settled","reply":{"text":"yes"}}),
        json!({"to":"B","status":"settled","reply":""}),
    ];
    assert_eq!(combined_summary(&entries),"A answered. B finished its turn without replying. a teammate never answered: NOT sent. Nothing reached them; you may resend.");
    for status in ["queued", "claimed", "pending"] {
        assert!(
            outcome_line("A", &json!({"status":status,"target_state":"working"}))
                .ends_with("NOT wake you; tell your user, do not resend.")
        );
    }
    assert!(outcome_line("B", &json!({"status":"ambiguous"})).ends_with("back; do not resend."));
    assert_eq!(
        outcome_line("C", &json!({"status":"cancelled"})),
        "C never answered: the request was cancelled."
    );
}
