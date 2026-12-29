//! Validate the loop claim again immediately before execution.
use serde_json::Value;
pub const LOOP_TICK_METADATA: &str = "loop_tick_id";
pub fn claim_of_identity(identity: &str) -> Option<String> {
    if !identity.starts_with(r#"["loop-tick""#) {
        return None;
    }
    let [_, _, claim]: [Value; 3] = serde_json::from_str(identity).ok()?;
    claim.as_str().map(str::to_owned)
}
pub fn loop_tick_id(event: &Value) -> Option<String> {
    event["metadata"][LOOP_TICK_METADATA]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| claim_of_identity(event["message_id"].as_str()?))
}
pub fn loop_tick_is_current(
    event: &Value,
    session: &str,
    paused: bool,
    mut owns: impl FnMut(&str, &str) -> bool,
    mut abandon_keep_due: impl FnMut(&str, &str),
) -> bool {
    let Some(tick) = loop_tick_id(event) else {
        return true;
    };
    let original = event["metadata"]["gateway_session_id"]
        .as_str()
        .filter(|s| *s != session);
    for sid in std::iter::once(session)
        .chain(original)
        .filter(|s| !s.is_empty())
    {
        if owns(sid, &tick) {
            if paused {
                abandon_keep_due(sid, &tick);
            }
            return !paused;
        }
    }
    false
}
