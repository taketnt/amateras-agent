//! Only a dispatcher-owned run may continue a Kanban transcript with write access.
use crate::{
    gateway::session_context::SessionContext,
    persistence::{conversation::sessions::SessionRepository, core::identity::SessionId},
};
use serde_json::Value;

pub const REFUSAL_KEY: &str = "cli.resume.kanban_owned";

/// Only pass the supervisor's trusted launch environment here. User arguments are not grants.
pub fn dispatcher_owned_run(ctx: &SessionContext, launch: &Value) -> bool {
    !ctx.get_session_env("AMATERAS_KANBAN_TASK", launch, "")
        .trim()
        .is_empty()
}
pub fn classify_resume<E>(
    id: &str,
    owned_run: bool,
    probe: impl FnOnce() -> Result<Option<bool>, E>,
    on_error: impl FnOnce(E),
    translate: impl FnOnce(&str, &str) -> String,
) -> Option<String> {
    if id.is_empty() || owned_run {
        return None;
    }
    match probe() {
        Ok(Some(true)) => Some(translate(REFUSAL_KEY, id)),
        Ok(_) => None,
        Err(e) => {
            on_error(e);
            None
        }
    }
}
pub fn kanban_resume_refusal<R: SessionRepository>(
    db: &R,
    id: &str,
    ctx: &SessionContext,
    launch: &Value,
    on_error: impl FnOnce(R::Error),
    translate: impl FnOnce(&str, &str) -> String,
) -> Option<String> {
    classify_resume(
        id,
        dispatcher_owned_run(ctx, launch),
        || db.is_kanban_owned(SessionId::from(id)).map(Some),
        on_error,
        translate,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn positive_provenance_and_probe_failure() {
        let t = |_: &str, s: &str| s.to_owned();
        assert_eq!(
            classify_resume("s", false, || Ok::<_, ()>(Some(true)), |_| {}, t).as_deref(),
            Some("s")
        );
        assert_eq!(
            classify_resume::<()>("s", true, || panic!(), |_| {}, t),
            None
        );
        let mut warned = false;
        assert!(classify_resume("s", false, || Err(()), |_| warned = true, t).is_none());
        assert!(warned);
        assert!(!dispatcher_owned_run(
            &SessionContext::default(),
            &json!({"AMATERAS_KANBAN_TASK":" "})
        ));
    }
}
