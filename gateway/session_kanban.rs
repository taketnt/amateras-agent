//! Kanban worker claims. The connection must be pinned to the caller-authorized board.
use crate::persistence::authority::bindings::local_session_id;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

fn storage(_: rusqlite::Error) -> &'static str {
    "storage_unavailable"
}
pub struct Claim {
    board: String,
    task: String,
    run: i64,
    lock: String,
    profile: String,
    pub request_id: String,
    pub session_id: String,
}
impl Claim {
    pub fn new(
        params: &Value,
        board: &str,
        profile: &str,
        actor_profile: &str,
        principal: &str,
        native_owner: bool,
        capabilities: &[&str],
    ) -> Result<Self, &'static str> {
        if !native_owner || principal.is_empty() || !capabilities.contains(&"session:create") {
            return Err("permission_denied");
        }
        if actor_profile != profile || profile.is_empty() {
            return Err("profile_mismatch");
        }
        let map = params.as_object().ok_or("invalid_params")?;
        if map.keys().any(|k| {
            !matches!(
                k.as_str(),
                "board" | "task_id" | "run_id" | "claim_lock" | "db"
            )
        }) || board.is_empty()
            || params["board"] != board
            || !board
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("invalid_params");
        }
        let task = params["task_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid_params")?;
        let lock = params["claim_lock"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("invalid_params")?;
        let run = params["run_id"].as_i64().ok_or("invalid_params")?;
        let request_id = format!("kanban:{}", json!([board, task, run]));
        let session_id = local_session_id(profile, principal, &request_id).0;
        Ok(Self {
            board: board.into(),
            task: task.into(),
            run,
            lock: lock.into(),
            profile: profile.into(),
            request_id,
            session_id,
        })
    }
    fn check(&self, db: &Connection) -> Result<(), &'static str> {
        let valid:bool=db.query_row("SELECT exists(SELECT 1 FROM tasks t JOIN task_runs r ON r.id=t.current_run_id
            WHERE t.id=?1 AND r.task_id=t.id AND r.id=?2 AND t.status='running' AND r.status='running'
            AND t.claim_lock=?3 AND r.claim_lock=?3 AND t.assignee=?4)",
            params![self.task,self.run,self.lock,self.profile],|r|r.get(0)).map_err(storage)?;
        if !valid {
            return Err("stale_kanban_claim");
        }
        Ok(())
    }
    fn latest(&self, db: &Connection, kind: &str) -> Result<Option<Value>, &'static str> {
        let raw = db
            .query_row(
                "SELECT payload FROM task_events WHERE task_id=? AND run_id=? AND kind=?
            ORDER BY id DESC LIMIT 1",
                params![self.task, self.run, kind],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(storage)?;
        raw.map(|s| serde_json::from_str(&s).map_err(|_| "invalid_kanban_claim"))
            .transpose()
    }
    fn record(
        &self,
        db: &Connection,
        kind: &str,
        payload: &Value,
        now: i64,
    ) -> Result<(), &'static str> {
        db.execute(
            "INSERT INTO task_events(task_id,run_id,kind,payload,created_at) VALUES(?,?,?,?,?)",
            params![self.task, self.run, kind, payload.to_string(), now],
        )
        .map_err(storage)?;
        Ok(())
    }
    pub fn build_kanban_policy(
        &self,
        db: &Connection,
        build: impl FnOnce(&Value) -> Result<Value, &'static str>,
    ) -> Result<Value, &'static str> {
        self.check(db)?;
        if self.latest(db, "owner_admitted")?.is_some_and(|m| {
            m["request_id"] != self.request_id || m["session_id"] != self.session_id
        }) {
            return Err("stale_kanban_claim");
        }
        let (mut launch,mut context)=db.query_row("SELECT workspace_path,branch_name,tenant,title,body,model_override,
            provider_override,reasoning_effort,max_runtime_seconds,skills FROM tasks WHERE id=?",
            [&self.task],|r|{
                let cwd=r.get::<_,Option<String>>(0)?;
                let skills=r.get::<_,Option<String>>(9)?.and_then(|s|serde_json::from_str::<Value>(&s).ok())
                    .filter(Value::is_array).unwrap_or_else(||json!([]));
                let goal=[r.get::<_,Option<String>>(3)?,r.get::<_,Option<String>>(4)?].into_iter()
                    .flatten().filter(|s|!s.is_empty()).collect::<Vec<_>>().join("\n\n");
                Ok((json!({"source":"cli","cwd":cwd,"model":r.get::<_,Option<String>>(5)?,
                    "provider":r.get::<_,Option<String>>(6)?,"reasoning":r.get::<_,Option<String>>(7)?}),
                    json!({"workspace":cwd,"branch":r.get::<_,Option<String>>(1)?,"tenant":r.get::<_,Option<String>>(2)?,
                        "profile":self.profile,"goal_text":goal,"max_runtime_seconds":r.get::<_,Option<i64>>(8)?,"skills":skills})))
            }).map_err(storage)?;
        launch
            .as_object_mut()
            .unwrap()
            .retain(|_, v| !v.is_null() && v.as_str() != Some(""));
        let mut policy = build(&launch)?;
        if !policy.is_object() {
            return Err("invalid_params");
        }
        let request =
            json!({"source":"kanban","board":self.board,"task_id":self.task,"run_id":self.run});
        context
            .as_object_mut()
            .unwrap()
            .extend(request.as_object().unwrap().clone());
        context["claim_lock"] = json!(self.lock);
        policy["source"] = json!("kanban");
        policy["platform"] = json!("cli");
        let mut tools: Vec<_> = policy["toolsets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        tools.push("kanban".into());
        tools.sort_unstable();
        tools.dedup();
        policy["toolsets"] = json!(tools);
        policy["kanban_json"] = json!(context.to_string());
        policy["request_json"] = json!(request.to_string());
        Ok(policy)
    }
    pub fn admit_claim(
        &self,
        db: &mut Connection,
        owner_db: &str,
        birth: f64,
        now: i64,
    ) -> Result<bool, &'static str> {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage)?;
        self.check(&tx)?;
        if let Some(m) = self.latest(&tx, "owner_admitted")? {
            if m["session_id"] != self.session_id || m["request_id"] != self.request_id {
                return Err("stale_kanban_claim");
            }
            return Ok(false);
        }
        self.record(
            &tx,
            "owner_admitted",
            &json!({"db":owner_db,"session_id":self.session_id,
            "request_id":self.request_id,"pid":std::process::id(),"birth":birth}),
            now,
        )?;
        tx.commit().map_err(storage)?;
        Ok(true)
    }
    pub fn bound_claim_is_live(&self, db: &Connection) -> bool {
        self.check(db).is_ok()
            && self
                .latest(db, "worker_bound")
                .ok()
                .flatten()
                .is_some_and(|v| v["pid"] == std::process::id() && v["claim_lock"] == self.lock)
    }
    pub fn record_worker_result(
        &self,
        db: &mut Connection,
        exit: i64,
        output: &str,
        extras: &Value,
        now: i64,
    ) -> Result<(), &'static str> {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage)?;
        if !self.bound_claim_is_live(&tx) {
            return Err("stale_kanban_claim");
        }
        let mut data = json!({"pid":std::process::id(),"claim_lock":self.lock,"exit_code":exit,
            "last_output":output,"agent":self.profile});
        for k in ["failure_reason", "provider", "model", "pending_steer"] {
            if extras[k].as_str().is_some_and(|s| !s.is_empty()) {
                data[k] = extras[k].clone();
            }
        }
        if extras["failure_resets_at"]
            .as_f64()
            .is_some_and(|v| v > 0. && v.is_finite())
        {
            data["failure_resets_at"] = extras["failure_resets_at"].clone();
        }
        self.record(&tx, "worker_result", &data, now)?;
        tx.commit().map_err(storage)
    }
    pub fn record_worker_loss(
        &self,
        db: &mut Connection,
        reason: &str,
        pid: Option<u32>,
        bound: bool,
        now: i64,
    ) -> Result<(), &'static str> {
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage)?;
        self.check(&tx)?;
        self.record(
            &tx,
            "worker_lost",
            &json!({"reason":reason.chars().take(200).collect::<String>(),
            "claim_lock":self.lock,"run_id":self.run,"pid":pid,"bound":bound}),
            now,
        )?;
        tx.commit().map_err(storage)
    }
    pub fn worker_result(&self, db: &Connection) -> Result<Value, &'static str> {
        Ok(self
            .latest(db, "worker_result")?
            .filter(|v| v["claim_lock"] == self.lock)
            .unwrap_or_else(|| json!({})))
    }
    pub fn worker_exit_code(&self, db: &Connection) -> Result<i64, &'static str> {
        Ok(self.worker_result(db)?["exit_code"].as_i64().unwrap_or(1))
    }
}

crate::native::inputs::fields! {
    Params {
        board,
        run_id,
        task_id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        claim_lock,
        failure_reason,
        failure_resets_at,
        messages,
        pending_steer || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Context {
        board,
        profile,
    }
    Display {
        persist_user_display_metadata || {},
    }
    Frame {
        home,
        policy || {},
        route,
        scope || {},
    }
    Policy {
        model,
        provider,
    }
}

crate::native::inputs::required! {
    Context {
        board,
        branch,
        claim_lock,
        context,
        db,
        goal_max_turns,
        goal_mode,
        goal_text,
        max_runtime_seconds,
        profile,
        run_id,
        skills,
        task_id,
        tenant,
        workspace,
    }
    Frame {
        policy,
        text,
    }
    Params {
        board,
        claim_lock,
        db,
        run_id,
        task_id,
    }
    Run {
        claim_lock,
        status,
        task_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        db ["db"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Bound {
        claim_lock,
        pid,
    }
}

crate::native::inputs::edits! {
    Result {
        pop_pending_steer remove ["pending_steer"],
    }
}

crate::native::inputs::assign! {
    Context {
        set_db ["db"],
    }
    Payload {
        set_agent ["agent"],
        set_failure_reason ["failure_reason"],
        set_failure_resets_at ["failure_resets_at"],
        set_finite ["finite"] => true,
        set_model ["model"],
        set_pending_steer ["pending_steer"],
        set_provider ["provider"],
    }
}

crate::native::inputs::normalized! {
    Result {
        pending_steer_strip ["pending_steer"] trim true true => "",
    }
}
