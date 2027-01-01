//! Sessionless guide migration is serialized once per profile.
use super::session_contract::{AuthorityRefusal, SessionActor, SessionResult};
use serde_json::{json, Value};
use std::sync::Mutex;
pub trait Guide {
    fn retire_conversational_runs(&self) -> SessionResult<Vec<String>>;
    fn withdraw(&self, id: &str, method: &str);
    fn should_run(&self, assume_fresh: bool) -> SessionResult<bool>;
    fn progress(&self) -> SessionResult<Value>;
    fn legacy_state(&self, assume_fresh: bool) -> SessionResult<Value>;
    fn persist(
        &self,
        run: bool,
        step: Option<&Value>,
        restart: bool,
        offered: bool,
        sessionless: bool,
    ) -> SessionResult<()>;
}
#[derive(Default)]
pub struct Setup {
    migrated: Mutex<bool>,
}
fn authorize(actor: &SessionActor) -> SessionResult<()> {
    if actor.capabilities.contains("session:operator") {
        Ok(())
    } else {
        Err(AuthorityRefusal::new("permission_denied"))
    }
}
pub fn state(
    guide: &impl Guide,
    actor: &SessionActor,
    params: &Value,
    desktop_local: bool,
) -> SessionResult<Value> {
    authorize(actor)?;
    let fresh = params["assume_fresh"] == true;
    if params["sessionless"] != true {
        return guide.legacy_state(fresh);
    }
    let mut result = guide.progress()?;
    if !result.is_object() {
        return Err(AuthorityRefusal::new("storage_unavailable"));
    }
    result["run"] = json!(guide.should_run(fresh)?);
    result["eligible"] = json!(desktop_local);
    Ok(result)
}
impl Setup {
    pub fn set_run(
        &self,
        guide: &impl Guide,
        actor: &SessionActor,
        params: &Value,
        desktop_local: bool,
    ) -> SessionResult<Value> {
        authorize(actor)?;
        let invalid = || AuthorityRefusal::new("invalid_params");
        let run = params["run"].as_bool().ok_or_else(invalid)?;
        for field in ["sessionless", "restart", "mark_profile_offered"] {
            if params.get(field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid());
            }
        }
        let sessionless = params["sessionless"] == true;
        if sessionless {
            let mut migrated = self
                .migrated
                .lock()
                .map_err(|_| AuthorityRefusal::new("storage_unavailable"))?;
            if !*migrated {
                for sid in guide.retire_conversational_runs()? {
                    guide.withdraw(&sid, "setup_beat")
                }
                *migrated = true;
            }
        }
        guide.persist(
            run,
            params.get("step").filter(|_| sessionless),
            sessionless && params["restart"] == true,
            params["mark_profile_offered"] == true,
            sessionless,
        )?;
        state(
            guide,
            actor,
            &json!({"sessionless":sessionless}),
            desktop_local,
        )
    }
}

crate::native::inputs::fields! {
    Params {
        assume_fresh,
        sessionless,
    }
}

crate::native::inputs::checks! {
    Params {
        has_assume_fresh ["assume_fresh"] truthy,
        has_sessionless ["sessionless"] truthy,
    }
}
