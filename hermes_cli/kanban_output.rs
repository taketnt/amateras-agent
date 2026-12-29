//! Shared Kanban text, JSON and bulk operation output.
use super::kanban_workflow::DEFAULT_WORKFLOW;
use crate::cron::jobs_time::{schedule_wall, utc_iso};
use serde_json::{json, Value};
use std::io::{self, Write};
pub const TASK_DICT_FIELDS: &[&str] = &[
    "id",
    "title",
    "body",
    "assignee",
    "status",
    "priority",
    "tenant",
    "workspace_kind",
    "workspace_path",
    "branch_name",
    "project_id",
    "created_by",
    "created_at",
    "started_at",
    "completed_at",
    "result",
    "skills",
    "max_runtime_seconds",
    "max_retries",
    "model_override",
    "provider_override",
    "session_id",
    "workflow_template_id",
    "current_step_key",
    "completion_contract",
    "last_failure_error",
    "scheduled_until",
];
pub const SHOW_RUN_FIELDS: &[&str] = &[
    "id",
    "profile",
    "step_key",
    "status",
    "outcome",
    "summary",
    "error",
    "metadata",
    "worker_pid",
    "started_at",
    "ended_at",
];
pub const RUNS_RUN_FIELDS: &[&str] = &[
    "id",
    "profile",
    "status",
    "outcome",
    "started_at",
    "ended_at",
    "summary",
    "error",
    "metadata",
    "worker_pid",
    "step_key",
];
pub const ATTACHMENT_FIELDS: &[&str] = &[
    "id",
    "filename",
    "content_type",
    "size",
    "uploaded_by",
    "stored_path",
    "created_at",
];
pub fn fmt_ts(ts: Option<i64>) -> String {
    ts.filter(|&n| n != 0)
        .and_then(|n| schedule_wall(n as f64, None))
        .and_then(|w| utc_iso(w).get(..16).map(|s| s.replace('T', " ")))
        .unwrap_or_default()
}
pub fn print_json(out: &mut impl Write, obj: &Value, ascii: bool) -> io::Result<()> {
    let text = serde_json::to_string_pretty(obj).map_err(io::Error::other)?;
    if ascii {
        for unit in text.encode_utf16() {
            if unit <= 126 {
                out.write_all(&[unit as u8])?;
            } else {
                write!(out, "\\u{unit:04x}")?;
            }
        }
        writeln!(out)
    } else {
        writeln!(out, "{text}")
    }
}
pub fn json_out(out: &mut impl Write, enabled: bool, obj: &Value, ascii: bool) -> io::Result<bool> {
    if enabled {
        print_json(out, obj, ascii)?;
    }
    Ok(enabled)
}
pub fn fmt_counts(counts: &Value, empty: &str) -> String {
    let mut rows: Vec<_> = counts.as_object().into_iter().flatten().collect();
    rows.sort_by_key(|(k, _)| *k);
    if rows.is_empty() {
        return empty.into();
    }
    rows.into_iter()
        .map(|(k, v)| {
            format!(
                "{k}={}",
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}
pub fn err(stderr: &mut impl Write, msg: &str, rc: i32) -> io::Result<i32> {
    writeln!(stderr, "{msg}")?;
    Ok(rc)
}
pub fn bulk_apply<'a>(
    ids: impl IntoIterator<Item = &'a str>,
    mut op: impl FnMut(&str) -> bool,
    ok_msg: impl Fn(&str) -> String,
    fail_msg: impl Fn(&str) -> String,
    out: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<i32> {
    let mut rc = 0;
    for id in ids {
        if op(id) {
            writeln!(out, "{}", ok_msg(id))?;
        } else {
            rc = err(stderr, &fail_msg(id), 1)?;
        }
    }
    Ok(rc)
}
pub fn fmt_task_line(task: &Value) -> String {
    let s = |key: &str| task[key].as_str().unwrap_or("");
    let status = s("status");
    let icon = if status == "archived" {
        "—"
    } else {
        DEFAULT_WORKFLOW.column(status).map_or("?", |c| c.icon)
    };
    let assignee = if s("assignee").is_empty() {
        "(unassigned)"
    } else {
        s("assignee")
    };
    let tenant = if s("tenant").is_empty() {
        String::new()
    } else {
        format!(" [{}]", s("tenant"))
    };
    format!(
        "{icon} {}  {status:8}  {assignee:20}{tenant}  {}",
        s("id"),
        s("title")
    )
}
pub fn obj_dict(obj: &Value, fields: &[&str]) -> Value {
    Value::Object(fields.iter().map(|&k| (k.into(), obj[k].clone())).collect())
}
pub fn task_to_dict(task: &Value) -> Value {
    let mut d = obj_dict(task, TASK_DICT_FIELDS);
    if !d["skills"].is_array() {
        d["skills"] = json!([]);
    }
    d
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escape_unicode_and_select_safe_fields() {
        let mut out = vec![];
        print_json(&mut out, &json!("😀"), true).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "\"\\ud83d\\ude00\"\n");
        let t = json!({"status":"done","id":"t","title":"Done","claim_lock":"hidden"});
        assert!(fmt_task_line(&t).starts_with("✓ t  done"));
        assert!(task_to_dict(&t).get("claim_lock").is_none());
        assert_eq!(fmt_counts(&json!({"b":1,"a":2}), ""), "a=2, b=1");
    }
}
