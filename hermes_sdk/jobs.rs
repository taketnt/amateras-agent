//! Public Kanban lifecycle projections. No process control or scheduler ownership.
use super::ids::TaskId;
use serde_json::{Map, Value};
#[derive(Clone)]
pub struct Job {
    pub profile_name: String,
    pub board: Option<String>,
    pub task_id: TaskId,
    pub assignee: Option<String>,
    pub run_id: Option<i64>,
}
#[derive(Clone)]
pub enum JobEvent {
    TaskClaimed(Job),
    TaskCompleted {
        job: Job,
        summary: Option<String>,
    },
    TaskBlocked {
        job: Job,
        reason: Option<String>,
    },
    WorkerSpawned {
        job: Job,
        worker_pid: Option<i64>,
    },
    WorkerExited {
        job: Job,
        worker_pid: Option<i64>,
        exit_kind: String,
        exit_code: Option<i64>,
        outcome: String,
        retry_status: Option<String>,
    },
    StaleClaim {
        job: Job,
        worker_pid: Option<i64>,
        heartbeat_stale: bool,
        retry_status: Option<String>,
    },
    TaskUpdated {
        job: Job,
        changed_fields: Vec<String>,
    },
    DispatchTick {
        profile_name: String,
        board: Option<String>,
        dry_run: bool,
        outcome: String,
        result: Map<String, Value>,
    },
}
fn required(v: &Value, k: &str) -> Result<String, &'static str> {
    v[k].as_str().map(str::to_owned).ok_or("missing event text")
}
fn optional(v: &Value, k: &str) -> Result<Option<String>, &'static str> {
    if v[k].is_null() {
        Ok(None)
    } else {
        required(v, k).map(Some)
    }
}
fn number(v: &Value, k: &str) -> Result<Option<i64>, &'static str> {
    if v[k].is_null() {
        Ok(None)
    } else {
        v[k].as_i64().map(Some).ok_or("invalid event number")
    }
}
impl JobEvent {
    pub fn from_snapshot(kind: &str, v: &Value) -> Result<Self, &'static str> {
        let profile_name = required(v, "profile_name")?;
        let board = optional(v, "board")?;
        if kind == "DispatchTick" {
            return Ok(Self::DispatchTick {
                profile_name,
                board,
                dry_run: v["dry_run"].as_bool().ok_or("missing dry_run")?,
                outcome: required(v, "outcome")?,
                result: v["result"]
                    .as_object()
                    .cloned()
                    .ok_or("invalid dispatch result")?,
            });
        }
        let job = Job {
            profile_name,
            board,
            task_id: TaskId(required(v, "task_id")?),
            assignee: optional(v, "assignee")?,
            run_id: number(v, "run_id")?,
        };
        let worker_pid = number(v, "worker_pid")?;
        Ok(match kind {
            "TaskClaimed" => Self::TaskClaimed(job),
            "TaskCompleted" => Self::TaskCompleted {
                job,
                summary: optional(v, "summary")?,
            },
            "TaskBlocked" => Self::TaskBlocked {
                job,
                reason: optional(v, "reason")?,
            },
            "WorkerSpawned" => Self::WorkerSpawned { job, worker_pid },
            "WorkerExited" => Self::WorkerExited {
                job,
                worker_pid,
                exit_kind: required(v, "exit_kind")?,
                exit_code: number(v, "exit_code")?,
                outcome: required(v, "outcome")?,
                retry_status: optional(v, "retry_status")?,
            },
            "StaleClaim" => Self::StaleClaim {
                job,
                worker_pid,
                heartbeat_stale: v["heartbeat_stale"]
                    .as_bool()
                    .ok_or("missing stale state")?,
                retry_status: optional(v, "retry_status")?,
            },
            "TaskUpdated" => Self::TaskUpdated {
                job,
                changed_fields: v["changed_fields"]
                    .as_array()
                    .ok_or("invalid changed fields")?
                    .iter()
                    .map(|s| s.as_str().map(str::to_owned).ok_or("invalid changed field"))
                    .collect::<Result<_, _>>()?,
            },
            _ => return Err("unknown job event"),
        })
    }
}
