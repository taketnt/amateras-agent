//! Submit a single, already authorized local board claim and wait for a settled receipt.
//! Never run an agent, forward credentials or select a remote gateway.
use super::kanban_db_connect::{resolve_busy_timeout_ms, write_txn};
use crate::gateway::{session_contract::SessionActor, session_kanban::Claim};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path, time::Duration};

pub const OWNER_WAIT_S: u64 = 180;
pub const ADMISSION_ANSWER_MARGIN_S: u64 = 60;
pub const KANBAN_WORKER_EXIT_TRAILER: &str = "[kanban-worker-exit] rc=";
const BUSY_MAX_RETRIES: u64 = 5;
pub fn admission_answer_budget() -> Duration {
    Duration::from_millis(resolve_busy_timeout_ms().saturating_mul(BUSY_MAX_RETRIES + 1))
        + Duration::from_secs(ADMISSION_ANSWER_MARGIN_S)
}
pub fn backoff(failures: u32, jitter: f64) -> Duration {
    let base = 1u32 << failures.saturating_sub(1).min(3);
    let j = if jitter.is_finite() {
        jitter.clamp(0., 1.)
    } else {
        0.
    };
    Duration::from_secs_f64(f64::from(base) * (1. + j))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Refused,
    Storage,
    Transport,
    Restarting,
    InvalidReceipt,
    Unknown,
    Cancelled,
    Silent,
}
impl Failure {
    pub fn rpc(reason: &str) -> Self {
        if matches!(reason, "runtime_draining" | "runtime_retired") {
            Self::Restarting
        } else {
            Self::Refused
        }
    }
    pub fn unavailable(state: &str, reason: &str) -> Self {
        if matches!(state, "draining" | "starting")
            || matches!(
                reason,
                "invalid_control_peer" | "incomplete_control_response" | "invalid_control_response"
            )
        {
            Self::Restarting
        } else {
            Self::Refused
        }
    }
    pub fn restartable(self) -> bool {
        matches!(self, Self::Transport | Self::Restarting)
    }
}
pub type WorkerResult<T> = Result<T, Failure>;
pub type Environment = BTreeMap<String, String>;
pub fn owner_environment(worker: &Environment) -> Environment {
    worker
        .iter()
        .filter(|(key, _)| {
            let k = key.to_ascii_uppercase();
            (!k.starts_with("AMATERAS_KANBAN_")
                || matches!(
                    k.as_str(),
                    "AMATERAS_KANBAN_HOME" | "AMATERAS_KANBAN_BUSY_TIMEOUT_MS"
                ))
                && !matches!(
                    k.as_str(),
                    "AMATERAS_SESSION_SOURCE" | "AMATERAS_TENANT" | "TERMINAL_CWD"
                )
                && !k.starts_with("HERMES_")
                && ![
                    "SECRET",
                    "PASSWORD",
                    "TOKEN",
                    "CREDENTIAL",
                    "API_KEY",
                    "ACCESS_KEY",
                    "SSH_AUTH_SOCK",
                ]
                .iter()
                .any(|m| k.contains(*m))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

pub struct Assignment<'a> {
    pub board: &'a str,
    pub profile: &'a str,
    pub actor: &'a SessionActor,
    pub host_prefix: &'a str,
    pub fingerprint: Option<&'a str>,
}
/// Only an authenticated, same-machine owner may implement this contract.
/// Approval is bound to the pinned database, profile, task and run. The channel
/// must close and cancel its event drain on drop, even on timeout.
pub trait WorkerHost {
    type Channel;
    fn authorized(&self, assignment: &Assignment<'_>, db: &Path, task: &str, run: i64) -> bool;
    /// Skip owners waiting for a restart after this turn. Drain non-receipt events concurrently.
    fn connect_local_draining(
        &mut self,
        profile: &str,
        clean_env: &Environment,
    ) -> WorkerResult<Self::Channel>;
    /// kanban.run must deduplicate the same claim across reconnects.
    fn rpc(
        &mut self,
        channel: &mut Self::Channel,
        method: &str,
        params: &Value,
        timeout: Duration,
    ) -> WorkerResult<Value>;
    fn monotonic(&self) -> Duration;
    fn wait(&mut self, delay: Duration) -> WorkerResult<()>;
    fn jitter(&mut self) -> f64;
    /// A private task log, with host redaction. Flush the final trailer.
    fn output(&mut self, stderr: bool, line: &str);
}
struct Attempt<'a> {
    assignment: &'a Assignment<'a>,
    db_path: &'a Path,
    task: &'a str,
    run: i64,
    params: Value,
    claim: Claim,
}
fn register_worker(db: &mut Connection, attempt: &Attempt<'_>) -> WorkerResult<bool> {
    let a = attempt.assignment;
    let lock = attempt.params["claim_lock"]
        .as_str()
        .ok_or(Failure::Refused)?;
    let pid = std::process::id();
    let fingerprint = a
        .fingerprint
        .filter(|s| !s.is_empty())
        .unwrap_or("unverified");
    write_txn(db,false,|tx|{
        let row=tx.query_row("SELECT t.worker_pid,r.worker_pid FROM tasks t JOIN task_runs r
            ON r.id=t.current_run_id AND r.task_id=t.id WHERE t.id=?1 AND r.id=?2
            AND t.status='running' AND r.status='running' AND t.claim_lock=?3 AND r.claim_lock=?3
            AND t.assignee=?4",params![attempt.task,attempt.run,lock,a.profile],
            |r|Ok((r.get::<_,Option<u32>>(0)?,r.get::<_,Option<u32>>(1)?))).optional()?;
        let Some((task_pid,run_pid))=row else{return Ok(false);};
        if [task_pid,run_pid].into_iter().flatten().any(|p|p!=pid){return Ok(false);}
        if task_pid.is_some()||!lock.starts_with(a.host_prefix){return Ok(true);}
        tx.execute("UPDATE tasks SET worker_pid=?1,worker_started_at=?2 WHERE id=?3",params![pid,fingerprint,attempt.task])?;
        tx.execute("UPDATE task_runs SET worker_pid=?1,worker_started_at=?2 WHERE id=?3",params![pid,fingerprint,attempt.run])?;
        tx.execute("INSERT INTO task_events(task_id,run_id,kind,payload,created_at) VALUES(?1,?2,'worker_registered',?3,unixepoch())",
            params![attempt.task,attempt.run,json!({"pid":pid,"started_at":fingerprint}).to_string()])?;
        Ok(true)
    }).map_err(|_|Failure::Storage)
}
fn run_claim(
    host: &mut impl WorkerHost,
    db: &Connection,
    attempt: &Attempt<'_>,
    env: &Environment,
) -> WorkerResult<i64> {
    let mut answered = host.monotonic();
    let mut failures = 0u32;
    let mut admission: Option<String> = None;
    let sid = &attempt.claim.session_id;
    loop {
        let seen = answered;
        let result = (|| -> WorkerResult<()> {
            if !host.authorized(
                attempt.assignment,
                attempt.db_path,
                attempt.task,
                attempt.run,
            ) {
                return Err(Failure::Refused);
            }
            let mut channel = host.connect_local_draining(attempt.assignment.profile, env)?;
            loop {
                if !host.authorized(
                    attempt.assignment,
                    attempt.db_path,
                    attempt.task,
                    attempt.run,
                ) {
                    return Err(Failure::Refused);
                }
                let receipt = if let Some(id) = admission.as_deref() {
                    host.rpc(
                        &mut channel,
                        "prompt.receipt",
                        &json!({"session_id":sid,"admission_id":id}),
                        Duration::from_secs(30),
                    )?
                } else {
                    let accepted = host.rpc(
                        &mut channel,
                        "kanban.run",
                        &attempt.params,
                        admission_answer_budget(),
                    )?;
                    if accepted["session_id"].as_str() != Some(sid.as_str()) {
                        return Err(Failure::InvalidReceipt);
                    }
                    let receipt = &accepted["receipt"];
                    let id = receipt["admission_id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or(Failure::InvalidReceipt)?;
                    admission = Some(id.to_owned());
                    host.output(true, &format!("Session: {sid}"));
                    receipt.clone()
                };
                if receipt["admission_id"].as_str() != admission.as_deref()
                    || receipt
                        .get("session_id")
                        .is_some_and(|s| s.as_str() != Some(sid.as_str()))
                {
                    return Err(Failure::InvalidReceipt);
                }
                answered = host.monotonic();
                match receipt["status"].as_str() {
                    Some("terminal") => return Ok(()),
                    Some("unknown") => return Err(Failure::Unknown),
                    Some("queued" | "started") => host.wait(Duration::from_secs(1))?,
                    _ => return Err(Failure::InvalidReceipt),
                }
            }
        })();
        match result {
            Ok(()) => {
                let result = attempt
                    .claim
                    .worker_result(db)
                    .map_err(|_| Failure::Storage)?;
                if let Some(text) = result["last_output"].as_str().filter(|s| !s.is_empty()) {
                    host.output(false, text);
                }
                return Ok(result["exit_code"].as_i64().unwrap_or(1));
            }
            Err(e) if e.restartable() => {
                if host.monotonic().saturating_sub(answered) >= Duration::from_secs(OWNER_WAIT_S) {
                    return Err(Failure::Silent);
                }
                failures = if answered == seen {
                    failures.saturating_add(1)
                } else {
                    1
                };
                let delay = backoff(failures, host.jitter());
                host.wait(delay)?;
            }
            Err(e) => return Err(e),
        }
    }
}
/// The dispatcher must pass a pre-filtered worker environment and its authorized open board.
pub fn submit(
    host: &mut impl WorkerHost,
    db: &mut Connection,
    a: &Assignment<'_>,
    env: &Environment,
) -> WorkerResult<Option<i64>> {
    let get = |k: &str| {
        env.get(k)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(Failure::Refused)
    };
    if get("AMATERAS_TUI_GATEWAY_URL").is_ok()
        || a.host_prefix.len() < 2
        || !a.host_prefix.ends_with(':')
    {
        return Err(Failure::Refused);
    }
    let board = get("AMATERAS_KANBAN_BOARD")?;
    let task = get("AMATERAS_KANBAN_TASK")?;
    let run = get("AMATERAS_KANBAN_RUN_ID")?
        .parse::<i64>()
        .map_err(|_| Failure::Refused)?;
    let lock = get("AMATERAS_KANBAN_CLAIM_LOCK")?;
    let path = Path::new(get("AMATERAS_KANBAN_DB")?)
        .canonicalize()
        .map_err(|_| Failure::Storage)?;
    if !path.is_file()
        || db
            .path()
            .and_then(|s| Path::new(s).canonicalize().ok())
            .as_ref()
            != Some(&path)
        || run <= 0
        || !host.authorized(a, &path, task, run)
    {
        return Err(Failure::Refused);
    }
    let params = json!({"board":board,"task_id":task,"run_id":run,"claim_lock":lock,"db":path});
    let caps: Vec<_> = a.actor.capabilities.iter().map(String::as_str).collect();
    let claim = Claim::new(
        &params,
        a.board,
        a.profile,
        &a.actor.profile_id,
        &a.actor.subject,
        true,
        &caps,
    )
    .map_err(|_| Failure::Refused)?;
    let attempt = Attempt {
        assignment: a,
        db_path: &path,
        task,
        run,
        params,
        claim,
    };
    if !register_worker(db, &attempt)? {
        return Ok(None);
    }
    run_claim(host, db, &attempt, &owner_environment(env)).map(Some)
}
pub fn main(
    host: &mut impl WorkerHost,
    db: &mut Connection,
    a: &Assignment<'_>,
    env: &Environment,
) -> i64 {
    let rc = match submit(host, db, a, env) {
        Ok(None) => {
            host.output(true, "kanban: worker run was reclaimed before startup");
            return 0;
        }
        Ok(Some(code)) => code,
        Err(error) => {
            host.output(
                true,
                match error {
                    Failure::Unknown => "Kanban execution unknown. Retained by owner.",
                    Failure::Silent => "Kanban owner silent for at least 180 seconds.",
                    _ => "Kanban owner refused or worker request failed.",
                },
            );
            1
        }
    };
    host.output(true, &format!("\n{KANBAN_WORKER_EXIT_TRAILER}{rc}"));
    rc
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_BOARD", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_DB", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
    ]
};

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        exit_code => 1,
        last_output,
    }
}

crate::native::inputs::required! {
    Accepted {
        receipt,
        session_id,
    }
    Params {
        claim_lock,
        run_id,
        task_id,
    }
    Receipt {
        admission_id,
        status,
    }
    Result {
        last_output,
    }
}

crate::native::inputs::checks! {
    Result {
        has_last_output ["last_output"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    #[derive(Default)]
    struct Host {
        now: Duration,
        answers: VecDeque<WorkerResult<Value>>,
        methods: Vec<String>,
        lines: Vec<String>,
    }
    impl WorkerHost for Host {
        type Channel = ();
        fn authorized(&self, _: &Assignment<'_>, _: &Path, _: &str, _: i64) -> bool {
            true
        }
        fn connect_local_draining(&mut self, _: &str, env: &Environment) -> WorkerResult<()> {
            assert!(!env.contains_key("AMATERAS_KANBAN_CLAIM_LOCK"));
            Ok(())
        }
        fn rpc(&mut self, _: &mut (), method: &str, _: &Value, _: Duration) -> WorkerResult<Value> {
            self.methods.push(method.into());
            self.answers.pop_front().unwrap()
        }
        fn monotonic(&self) -> Duration {
            self.now
        }
        fn wait(&mut self, delay: Duration) -> WorkerResult<()> {
            self.now += delay;
            Ok(())
        }
        fn jitter(&mut self) -> f64 {
            0.
        }
        fn output(&mut self, _: bool, line: &str) {
            self.lines.push(line.into());
        }
    }
    #[test]
    fn reconnect_keeps_admission_and_does_not_repeat_the_turn() {
        let actor = SessionActor {
            subject: "worker".into(),
            profile_id: "p".into(),
            transport_id: "local".into(),
            capabilities: ["session:create".into()].into(),
        };
        let a = Assignment {
            board: "default",
            profile: "p",
            actor: &actor,
            host_prefix: "local:",
            fingerprint: None,
        };
        let params = json!({"task_id":"t","board":"default","run_id":1,"claim_lock":"local:x"});
        let claim = Claim::new(
            &params,
            "default",
            "p",
            "p",
            "worker",
            true,
            &["session:create"],
        )
        .unwrap();
        let mut host = Host::default();
        host.answers.extend([Err(Failure::Transport),Ok(json!({"session_id":claim.session_id,"receipt":{"status":"started","admission_id":"a"}})),
            Err(Failure::Restarting),Ok(json!({"status":"unknown","admission_id":"a"}))]);
        let attempt = Attempt {
            assignment: &a,
            db_path: Path::new("board"),
            task: "t",
            run: 1,
            params,
            claim,
        };
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(super::super::kanban_db::SCHEMA_SQL)
            .unwrap();
        assert_eq!(register_worker(&mut db, &attempt), Ok(false));
        assert_eq!(
            run_claim(&mut host, &db, &attempt, &Environment::new()),
            Err(Failure::Unknown)
        );
        assert_eq!(
            host.methods,
            [
                "kanban.run",
                "kanban.run",
                "prompt.receipt",
                "prompt.receipt"
            ]
        );
        assert_eq!(host.lines.len(), 1);
    }
    #[test]
    fn bounded_wait_and_scrub() {
        assert_eq!(backoff(1, 0.), Duration::from_secs(1));
        assert_eq!(backoff(80, 1.), Duration::from_secs(16));
        let env = [
            "AMATERAS_KANBAN_BUSY_TIMEOUT_MS",
            "AMATERAS_KANBAN_CLAIM_LOCK",
            "AMATERAS_TENANT",
            "TERMINAL_CWD",
            "AMATERAS_KANBAN_TASK",
        ]
        .into_iter()
        .map(|k| (k.into(), "1".into()))
        .collect();
        assert_eq!(owner_environment(&env).len(), 1);
        assert!(!Failure::rpc("permission_denied").restartable());
    }
}
