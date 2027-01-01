//! Turn-local finite mode. Worker handles cannot register holds after the owner exits.
use super::{
    session_context::SessionContext,
    session_contract::{AuthorityRefusal, SessionResult},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex},
};
static HELD: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);
pub const FINITE_CLARIFY_NOTICE:&str="single-query mode: no user available to answer. Pick the best choices using your own judgment, or make the most reasonable assumption you can, and continue.";
pub fn finite_clarify_reply() -> Value {
    json!({"answers":{},"outcome":"undelivered","notice":FINITE_CLARIFY_NOTICE})
}
#[derive(Clone, Default)]
pub struct FiniteTurn {
    finite: Option<bool>,
    unattended: bool,
    launched: bool,
    holds: Arc<Mutex<Option<HashSet<String>>>>,
}
pub struct TurnScope(FiniteTurn);
impl TurnScope {
    pub fn turn(&self) -> &FiniteTurn {
        &self.0
    }
}
pub fn finite_turn_scope(finite: Option<bool>, unattended: bool, launched: bool) -> TurnScope {
    let active = finite == Some(true);
    TurnScope(FiniteTurn {
        finite,
        unattended: active && unattended,
        launched: active && launched,
        holds: Arc::new(Mutex::new(active.then(HashSet::new))),
    })
}
impl FiniteTurn {
    pub fn finite_turn_required(&self) -> Option<bool> {
        self.finite
    }
    pub fn unattended_turn(&self) -> bool {
        self.unattended
    }
    pub fn amateras_launched_turn(&self) -> bool {
        self.launched
    }
    pub fn is_finite_turn(&self, context: &SessionContext, host: &Value) -> bool {
        self.finite.unwrap_or_else(|| {
            context.get_session_env("AMATERAS_SINGLE_QUERY_SESSION", host, "") == "1"
        })
    }
    pub fn hold_for_finite_turn(&self, id: &str) -> bool {
        let mut guard = self.holds.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ids) = guard.as_mut() else {
            return false;
        };
        if ids.insert(id.to_owned()) {
            *HELD
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(id.to_owned())
                .or_default() += 1;
        }
        true
    }
}
impl Drop for TurnScope {
    fn drop(&mut self) {
        let mut guard = self.0.holds.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ids) = guard.take() {
            let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
            for id in ids {
                if let Some(count) = held.get_mut(&id) {
                    *count -= 1;
                    if *count == 0 {
                        held.remove(&id);
                    }
                }
            }
        }
    }
}
pub fn held_for_finite_turn(id: &str) -> bool {
    HELD.lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains_key(id)
}
pub struct Submitter<'a> {
    pub native_owner: bool,
    pub user_id: Option<&'a str>,
    pub subject: &'a str,
    pub platform: &'a str,
}
pub fn admit_finite(params: &Value, submitter: Option<&Submitter<'_>>) -> SessionResult<Value> {
    let invalid = || AuthorityRefusal::new("invalid_params");
    let mut out = json!({});
    for key in ["finite", "unattended", "hermes_launched"] {
        if let Some(v) = params.get(key) {
            let flag = v.as_bool().ok_or_else(invalid)?;
            if key != "finite" {
                if !flag {
                    continue;
                }
                if params["finite"] != true {
                    return Err(invalid());
                }
                if key == "unattended"
                    && submitter.is_some_and(|s| {
                        !s.native_owner || s.user_id != Some(s.subject) || s.platform != "cli"
                    })
                {
                    return Err(invalid());
                }
            }
            out[key] = v.clone();
        }
    }
    Ok(out)
}
pub fn execute_finite_admission<R>(
    row: &Value,
    execute: impl FnOnce(&FiniteTurn, &Value) -> R,
) -> R {
    let p = &row["payload"];
    let turn = finite_turn_scope(
        Some(p["finite"] == true),
        p["unattended"] == true,
        p["hermes_launched"] == true,
    );
    execute(&turn.0, row)
}

crate::native::inputs::fields! {
    Params {
        finite,
        unattended,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        request_id,
        submission_ids,
    }
}

crate::native::inputs::required! {
    Params {
        finite,
        unattended,
    }
    Row {
        admission_id,
        payload,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        finite ["finite"],
        unattended ["unattended"],
    }
}

crate::native::inputs::checks! {
    Params {
        finite_is_not_true ["finite"] ne => true,
        has_unattended ["unattended"] truthy,
    }
}
