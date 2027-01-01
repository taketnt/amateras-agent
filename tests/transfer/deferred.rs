use super::{client::*, fixture::*, policy::*};
pub use amateras_agent::{
    gateway::session_deferred_pick::{apply_pending, policy_or_defer, reask_on_attach},
    tui_gateway::method_ctx::WithDeferredPolicy,
};
pub fn request(kind: &str, id: &str) -> Value {
    let mut p = match kind {
        "reset" => command("model", json!({"model":"reset"})),
        "inline" => command("model", json!({"model":"next","reasoning":"low"})),
        "other" => command("model", json!({"model":"another","provider":"custom"})),
        "clear" => command("reasoning", json!({"effort":null})),
        "persistent" | "medium" | "low" | "max" => command("reasoning", json!({"effort":kind})),
        _ => standard(kind),
    };
    p["request_id"] = json!(id);
    p
}
pub fn queue(repo: &SQLiteSessionRuntimeRepository, h: &mut Owner, p: &Value) -> ControlResult {
    policy_or_defer(repo, 4, "work", &actor(&["read", "control"]), p, h)
}
pub fn finish(db: &Connection) {
    db.execute("DELETE FROM session_admissions", []).unwrap();
}
pub fn drain(
    repo: &SQLiteSessionRuntimeRepository,
    h: &mut Owner,
    reask: bool,
) -> ControlResult<Vec<Value>> {
    apply_pending(
        repo,
        4,
        "work",
        &actor(&["read", "control"]),
        &root(),
        h,
        reask,
    )
}
pub fn count(h: &Owner, event: &str) -> usize {
    h.events.iter().filter(|s| **s == event).count()
}
