//! Explicit one-shot triage specification. No provider discovery or retries.
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

pub const SYSTEM_PROMPT: &str = r#"You are the Kanban triage specifier for the Amateras Agent board.
A user dropped a rough idea into the Triage column. Your job is to turn it
into a concrete, actionable task spec that an autonomous worker can pick up
and execute without further clarification.

Output a single JSON object with exactly two keys:

  {
    "title": "<tightened task title, <= 80 chars, imperative voice>",
    "body":  "<multi-line spec, see structure below>"
  }

The body MUST include these sections, each prefixed with a bold markdown
heading, in this order:

  **Goal** — one sentence, user-facing outcome.
  **Approach** — 2-5 bullets on how a worker should tackle it.
  **Acceptance criteria** — checklist of concrete, verifiable conditions.
  **Out of scope** — short list of things NOT to touch (omit if nothing
      obvious; never invent scope creep).

Rules:
  - Keep the tightened title close in meaning to the original idea — do
    NOT invent a different project.
  - If the original idea is already detailed, preserve its substance and
    just reformat into the sections above.
  - Never add invented requirements the user didn't hint at.
  - No preamble, no closing remarks, no code fences around the JSON.
  - Output only the JSON object and nothing else.
"#;
#[derive(Debug, Clone)]
pub struct SpecifyOutcome {
    pub task_id: String,
    pub ok: bool,
    pub reason: String,
    pub new_title: Option<String>,
}
pub fn max_tokens() -> i64 {
    std::env::var("AMATERAS_KANBAN_SPECIFY_MAX_TOKENS")
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(6000)
        .max(1500)
}
pub fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.into();
    }
    if limit == 0 {
        return String::new();
    }
    text.chars().take(limit - 1).collect::<String>() + "…"
}
pub fn extract_json_blob(raw: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(raw.get(raw.find('{')?..=raw.rfind('}')?)?).ok()?;
    v.is_object().then_some(v)
}
fn nonblank(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}
pub fn title_body(v: &Value) -> (Option<String>, Option<String>) {
    (
        nonblank(&v["title"]).map(|s| s.trim().into()),
        nonblank(&v["body"]).map(str::to_owned),
    )
}
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
pub fn task_prompt_fields(id: &str, title: &str, body: &str) -> Value {
    let n = body.chars().count();
    let body = if body.is_empty() {
        "(no body)".into()
    } else if n <= 100_000 {
        body.into()
    } else {
        format!("{}⟪AMATERAS-CONTEXT-COMPRESSION: {} of {} chars omitted here by Amateras's context compressor.⟫{}",
            body.chars().take(40_000).collect::<String>(),grouped(n-100_000),grouped(n),body.chars().skip(n-60_000).collect::<String>())
    };
    json!({"task_id":id,"title":truncate(title,400),"body":body})
}
pub fn list_triage_ids(db: &Connection, tenant: Option<&str>) -> rusqlite::Result<Vec<String>> {
    let mut st=db.prepare("SELECT id FROM tasks WHERE status='triage' AND (?1 IS NULL OR tenant=?1) ORDER BY priority DESC,created_at ASC")?;
    let rows = st.query_map([tenant], |r| r.get(0))?;
    rows.collect()
}
/// Only a trusted host can grant inference and mutation for this board.
/// Return a safe error class, never the provider's diagnostic string.
pub trait SpecifierHost {
    fn authorized(&self, task_id: &str) -> bool;
    fn profile(&self) -> Option<String> {
        None
    }
    fn call_aux(&mut self, task_id: &str, request: &Value) -> Result<String, &'static str>;
}
fn promote(
    db: &mut Connection,
    id: &str,
    title: Option<&str>,
    body: Option<&str>,
    author: &str,
    expected: (&str, &str),
) -> rusqlite::Result<bool> {
    super::kanban_db_connect::check_write(db)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previous=tx.query_row("SELECT coalesce(title,''),coalesce(body,'') FROM tasks WHERE id=?1 AND status='triage'",
        [id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?;
    let Some((old_title, old_body)) = previous else {
        return Ok(false);
    };
    if (old_title.as_str(), old_body.as_str()) != expected {
        return Ok(false);
    }
    let title = title.filter(|s| *s != old_title.as_str());
    let body = body.filter(|s| *s != old_body.as_str());
    let mut changed = vec![];
    if title.is_some() {
        changed.push("title");
    }
    if body.is_some() {
        changed.push("body");
    }
    if tx.execute("UPDATE tasks SET title=coalesce(?1,title),body=coalesce(?2,body),status='todo' WHERE id=?3 AND status='triage'",
        params![title,body,id])?!=1{return Ok(false);}
    if !changed.is_empty() && !author.trim().is_empty() {
        let comment = format!(
            "Specified — updated {} and promoted to todo.",
            changed.join(", ")
        );
        tx.execute("INSERT INTO task_comments(task_id,author,body,created_at) VALUES(?1,?2,?3,unixepoch())",params![id,author.trim(),comment])?;
    }
    let payload = (!changed.is_empty()).then(|| json!({"changed_fields":changed}).to_string());
    tx.execute("INSERT INTO task_events(task_id,run_id,kind,payload,created_at) VALUES(?1,NULL,'specified',?2,unixepoch())",params![id,payload])?;
    tx.commit()?;
    Ok(true)
}
pub fn specify_task(
    db: &mut Connection,
    id: &str,
    author: Option<&str>,
    timeout: Option<u64>,
    host: Option<&mut dyn SpecifierHost>,
) -> rusqlite::Result<SpecifyOutcome> {
    let fail = |reason: &str| {
        Ok(SpecifyOutcome {
            task_id: id.into(),
            ok: false,
            reason: reason.into(),
            new_title: None,
        })
    };
    let task = db
        .query_row(
            "SELECT status,coalesce(title,''),coalesce(body,'') FROM tasks WHERE id=?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((status, title, body)) = task else {
        return fail("unknown task id");
    };
    if status != "triage" {
        return fail(&format!("task is not in triage (status='{status}')"));
    }
    let Some(host) = host else {
        return fail("auxiliary client unavailable");
    };
    if !db.is_autocommit() || !host.authorized(id) {
        return fail("specification not authorized");
    }
    super::kanban_db_connect::check_write(db)?;
    let f = task_prompt_fields(id, &title, &body);
    let user = format!(
        "Task id: {id}\nCurrent title: {}\nCurrent body:\n{}\n",
        f["title"].as_str().unwrap_or_default(),
        f["body"].as_str().unwrap_or_default()
    );
    let request = json!({"task":"triage_specifier","messages":[{"role":"system","content":SYSTEM_PROMPT},{"role":"user","content":user}],
        "temperature":0.3,"max_tokens":max_tokens(),"timeout":timeout.filter(|n|*n>0).unwrap_or(120)});
    let response = match host.call_aux(id, &request) {
        Ok(v) => v,
        Err(kind) => {
            let kind = if kind.len() <= 64
                && kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                kind
            } else {
                "ProviderError"
            };
            return fail(&format!("LLM error: {kind}"));
        }
    };
    let raw = response.trim();
    if raw.is_empty() {
        return fail("LLM returned an empty response");
    }
    let expected = (title, body);
    let (title, body) = extract_json_blob(raw)
        .map(|v| title_body(&v))
        .unwrap_or_else(|| (None, Some(raw.into())));
    if title.is_none() && body.is_none() {
        return fail("LLM response missing title and body");
    }
    let author = author
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| host.profile().filter(|s| !s.is_empty()))
        .or_else(|| std::env::var("USER").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "specifier".into());
    if !host.authorized(id) {
        return fail("specification not authorized");
    }
    if !promote(
        db,
        id,
        title.as_deref(),
        body.as_deref(),
        &author,
        (&expected.0, &expected.1),
    )? {
        return fail("task moved out of triage before promotion");
    }
    super::kanban_db::recompute_ready(db, crate::cron::jobs_time::now_epoch() as i64, None)?;
    Ok(SpecifyOutcome {
        task_id: id.into(),
        ok: true,
        reason: "specified".into(),
        new_title: title,
    })
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new(
            "AMATERAS_KANBAN_SPECIFY_MAX_TOKENS",
            InputType::Integer,
            Some("6000"),
        ),
        Input::new("USER", InputType::Text, None),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    SpecifyOutcome {
        task_id,
        ok,
        reason => "",
        new_title => null,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Parsed {
        body,
        title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parsing() {
        let v = extract_json_blob("prefix {\"title\":\"  a \",\"body\":\" b \"} suffix").unwrap();
        assert_eq!(title_body(&v), (Some("a".into()), Some(" b ".into())));
        assert!(extract_json_blob("} {").is_none());
        assert_eq!(truncate("日本語", 2), "日…");
    }
    #[test]
    fn changed_status_refuses_write() -> rusqlite::Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE tasks(id TEXT,title TEXT,body TEXT,status TEXT);
            INSERT INTO tasks VALUES('x','task',NULL,'ready');",
        )?;
        assert!(!promote(
            &mut db,
            "x",
            Some("y"),
            None,
            "actor",
            ("task", "")
        )?);
        Ok(())
    }
}
