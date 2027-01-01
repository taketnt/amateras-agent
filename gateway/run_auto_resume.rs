//! Profile-local continuation plans. No model, worker or network client is created.
use super::{run_idle_gates::store_files, session_private_reply::resumed_private_turn};
use crate::utils::unchanged_empty::UnchangedEmpty;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const TICK_SECONDS: f64 = 15.;
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub fn session_route(unit: &Value, parse: impl FnOnce(&str) -> Value) -> Value {
    let task = &unit["task"];
    let key = text(unit, "origin_session");
    let p = parse(key);
    let sid = text(unit, "origin_session_id");
    let api = !sid.is_empty();
    let scope = text(task, "scope_id");
    let mut route = json!({"platform":if api{"api_server"}else{text(&p,"platform")},
        "chat_id":if api{sid}else{text(&p,"chat_id")},"chat_type":text(&p,"chat_type"),
        "thread_id":text(&p,"thread_id"),"user_id":text(task,"user_id"),"user_name":text(task,"user_name"),
        "scope_id":if scope.is_empty(){text(&p,"scope_id")}else{scope},
        "session_key":key,"session_id":text(unit,"parent_session_id"),"ui_session_id":text(unit,"origin_ui_session_id")});
    if api {
        route["session_history_delivery"] = json!("1");
    }
    route
}
pub struct Continuation {
    pub home: PathBuf,
    pub subagent_id: String,
    pub route: Value,
    pub private_turn: Option<Value>,
    pub async_delivery: bool,
    pub toolsets: Value,
    pub message: String,
}
pub fn plan(
    home: &Path,
    record: &Value,
    unit: &Value,
    message: &str,
    parse: impl FnOnce(&str) -> Value,
    authorized: impl FnOnce(&Path, &Value, &Value) -> bool,
) -> Result<Continuation, &'static str> {
    let route = session_route(unit, parse);
    let id = text(record, "subagent_id");
    if id.is_empty()
        || text(&route, "session_id").is_empty()
        || text(&route, "platform").is_empty()
        || text(&route, "chat_id").is_empty()
        || !authorized(home, record, &route)
    {
        return Err("route_unavailable");
    }
    let private_turn = resumed_private_turn(&route, text(&unit["task"], "private_to"));
    Ok(Continuation {
        home: home.into(),
        subagent_id: id.into(),
        route,
        private_turn,
        async_delivery: text(unit, "origin_session_id").is_empty(),
        toolsets: record["toolsets"].clone(),
        message: message.into(),
    })
}
pub fn continue_error(out: &Value, admission_failed: &str) -> Option<String> {
    if out["status"] == "dispatched" {
        return None;
    }
    if out["reason"] == admission_failed {
        return Some(format!("{admission_failed}: {}", text(out, "error")));
    }
    Some(
        ["error", "note"]
            .into_iter()
            .map(|k| text(out, k))
            .find(|s| !s.is_empty())
            .unwrap_or("the continue returned no dispatch")
            .into(),
    )
}
pub fn profile_homes(
    mut served: BTreeMap<String, PathBuf>,
    primary: &str,
    home: &Path,
) -> BTreeMap<String, PathBuf> {
    served
        .entry(
            if primary.is_empty() {
                "default"
            } else {
                primary
            }
            .to_owned(),
        )
        .or_insert_with(|| home.to_owned());
    served
}

pub struct ProfilePass {
    pub work: bool,
    pub max_children: usize,
    pub active: usize,
    pub candidates: Vec<Continuation>,
}
pub struct Watcher {
    idle: UnchangedEmpty<PathBuf>,
    next: f64,
}
impl Watcher {
    pub fn new(now: f64) -> Self {
        Self {
            idle: UnchangedEmpty::default(),
            next: now + 5.,
        }
    }
    pub fn tick_profiles(
        &mut self,
        now: f64,
        homes: &BTreeMap<String, PathBuf>,
        hand_backs_pending: bool,
        file_tooling: bool,
        mut scan: impl FnMut(&str, &Path) -> Result<ProfilePass, String>,
    ) -> (Vec<Continuation>, Vec<(String, String)>) {
        let mut plans = Vec::new();
        let mut failures = Vec::new();
        if !now.is_finite() || now < self.next {
            return (plans, failures);
        }
        self.next = now + TICK_SECONDS;
        for (name, home) in homes {
            let [db, wal] = store_files(home);
            if file_tooling && !db.exists() {
                continue;
            }
            let mut read = || {
                let pass = scan(name, home)?;
                let capacity = pass.max_children.saturating_sub(pass.active);
                let has_work = pass.work || !pass.candidates.is_empty();
                plans.extend(
                    pass.candidates
                        .into_iter()
                        .filter(|p| p.home == *home)
                        .take(capacity),
                );
                Ok::<_, String>(has_work)
            };
            let result = if hand_backs_pending || !file_tooling {
                read()
            } else {
                self.idle.has_work(
                    home.clone(),
                    [db, wal, home.join("config.yaml"), home.join(".env")],
                    read,
                )
            };
            if let Err(e) = result {
                failures.push((name.clone(), e));
            }
        }
        (plans, failures)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        toolsets || null,
    }
    Task {
        scope_id,
        user_id || "",
        user_name || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        chat_id => "",
        chat_type => "",
        platform => "",
        scope_id || "",
        thread_id => "",
    }
    Unit {
        task || {},
    }
}

crate::native::inputs::required! {
    Record {
        subagent_id,
    }
    Route {
        session_id,
        session_key,
    }
    Turn {
        model,
        runtime,
    }
    Unit {
        origin_session_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Out {
        error_or_note ["error", "note"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Out {
        error,
        note || "the continue returned no dispatch",
        reason,
        status,
    }
    Pr {
        data_collection,
        ignore,
        only,
        order,
        require_parameters => false,
        sort,
    }
    Turn {
        request_overrides,
    }
}

crate::native::inputs::checks! {
    Out {
        status_is_dispatched ["status"] eq => "dispatched",
    }
    Unit {
        has_origin_session ["origin_session"] truthy,
        has_origin_session_id ["origin_session_id"] truthy,
    }
}
