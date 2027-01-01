//! Usage mutations execute in the caller's transaction, including worker receipt writes.
use crate::persistence::conversation::usage::{
    AuxiliaryTaskUsage, PromptCacheClockRecord, TokenCounts, UsageDelta, UsageTotals,
    UsageTotalsQuery,
};
use rusqlite::{params, Connection, Error, OptionalExtension, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub fn ensure_usage_schema(db: &Connection) -> Result<()> {
    let mut query = db.prepare("SELECT name FROM pragma_table_info('sessions')")?;
    let existing = query
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<HashSet<_>>>()?;
    drop(query);
    for key in [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
        "api_call_count",
        "prompt_cache_clock",
    ] {
        if existing.contains(key) {
            continue;
        }
        let ty = if key == "prompt_cache_clock" {
            "TEXT"
        } else {
            "INTEGER NOT NULL DEFAULT 0"
        };
        db.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {key} {ty}"))?;
    }
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_model_usage(
      session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
      model TEXT NOT NULL DEFAULT '', task TEXT NOT NULL DEFAULT '',
      input_tokens INTEGER NOT NULL DEFAULT 0,output_tokens INTEGER NOT NULL DEFAULT 0,
      cache_read_tokens INTEGER NOT NULL DEFAULT 0,cache_write_tokens INTEGER NOT NULL DEFAULT 0,
      reasoning_tokens INTEGER NOT NULL DEFAULT 0,api_call_count INTEGER NOT NULL DEFAULT 0,
      first_seen REAL NOT NULL,last_seen REAL NOT NULL,PRIMARY KEY(session_id,model,task));
      CREATE INDEX IF NOT EXISTS idx_usage_model_task ON session_model_usage(model,task);",
    )?;
    // Column types follow the upstream DDL: the session estimate stays NULL until a
    // response is priced, and cost_status records that an estimate exists.
    for (table, name, ty) in [
        ("sessions", "estimated_cost_usd", "REAL"),
        ("sessions", "cost_status", "TEXT"),
        (
            "session_model_usage",
            "estimated_cost_usd",
            "REAL NOT NULL DEFAULT 0",
        ),
        ("session_model_usage", "cost_status", "TEXT"),
    ] {
        let present: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
            [table, name],
            |row| row.get(0),
        )?;
        if !present {
            db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {ty}"))?;
        }
    }
    Ok(())
}

/// The resolved model key must match update_token_counts for an unnamed reply.
pub(crate) fn add_response_cost(
    db: &Connection,
    sid: &str,
    model: &str,
    amount: f64,
) -> Result<()> {
    if !amount.is_finite() || amount < 0. {
        return Err(Error::InvalidQuery);
    }
    let sql = "UPDATE sessions SET estimated_cost_usd=coalesce(estimated_cost_usd,0)+?1,
        cost_status='estimated' WHERE id=?2 AND coalesce(estimated_cost_usd,0)+?1<=?3";
    if db.execute(sql, params![amount, sid, f64::MAX])? != 1 {
        return Err(Error::InvalidQuery);
    }
    let sql = "UPDATE session_model_usage SET estimated_cost_usd=coalesce(estimated_cost_usd,0)+?1,
        cost_status='estimated' WHERE session_id=?2 AND task=''
        AND model=coalesce(nullif(?3,''),(SELECT model FROM sessions WHERE id=?2),'')
        AND coalesce(estimated_cost_usd,0)+?1<=?4";
    if db.execute(sql, params![amount, sid, model, f64::MAX])? != 1 {
        return Err(Error::InvalidQuery);
    }
    Ok(())
}
pub fn update_token_counts(
    db: &Connection,
    sid: &str,
    delta: &UsageDelta,
    model: Option<&str>,
    absolute: bool,
    auxiliary: bool,
) -> Result<()> {
    delta.validate().map_err(|_| Error::InvalidQuery)?;
    if sid.is_empty() || auxiliary && delta.task.is_empty() {
        return Err(Error::InvalidQuery);
    }
    let t = &delta.tokens;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    db.execute(
        "INSERT INTO sessions(id,revision,phase,row_count,todos,started_at,source)
        VALUES(?,0,'new',0,'{\"todos\":[],\"revision\":0}',?,?) ON CONFLICT(id) DO NOTHING",
        params![sid, now, delta.source.as_deref().unwrap_or("unknown")],
    )?;
    let counts = [
        t.input_tokens,
        t.output_tokens,
        t.cache_read_tokens,
        t.cache_write_tokens,
        t.reasoning_tokens,
        delta.api_call_count,
    ];
    let any = counts.into_iter().any(|n| n > 0);
    if !auxiliary {
        db.execute("UPDATE sessions SET
            input_tokens=CASE WHEN ?7 THEN ?1 ELSE input_tokens+?1 END,
            output_tokens=CASE WHEN ?7 THEN ?2 ELSE output_tokens+?2 END,
            cache_read_tokens=CASE WHEN ?7 THEN ?3 ELSE cache_read_tokens+?3 END,
            cache_write_tokens=CASE WHEN ?7 THEN ?4 ELSE cache_write_tokens+?4 END,
            reasoning_tokens=CASE WHEN ?7 THEN ?5 ELSE reasoning_tokens+?5 END,
            api_call_count=CASE WHEN ?7 THEN ?6 ELSE api_call_count+?6 END,
            prompt_cache_clock=coalesce(?8,prompt_cache_clock),
            model=CASE WHEN ?9 AND (api_call_count=0 OR model IS NULL) THEN coalesce(nullif(?10,''),model) ELSE model END,
            source=CASE WHEN source IS NULL OR source='unknown' THEN coalesce(?11,source) ELSE source END
            WHERE id=?12",params![counts[0],counts[1],counts[2],counts[3],counts[4],counts[5],absolute,delta.prompt_cache_clock,any&&delta.task.is_empty(),model,delta.source,sid])?;
    }
    if !absolute && any {
        db.execute("INSERT INTO session_model_usage(session_id,model,task,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,reasoning_tokens,api_call_count,first_seen,last_seen)
            SELECT id,coalesce(nullif(?2,''),model,''),?3,?4,?5,?6,?7,?8,?9,?10,?10 FROM sessions WHERE id=?1
            ON CONFLICT(session_id,model,task) DO UPDATE SET input_tokens=input_tokens+excluded.input_tokens,
            output_tokens=output_tokens+excluded.output_tokens,cache_read_tokens=cache_read_tokens+excluded.cache_read_tokens,
            cache_write_tokens=cache_write_tokens+excluded.cache_write_tokens,reasoning_tokens=reasoning_tokens+excluded.reasoning_tokens,
            api_call_count=api_call_count+excluded.api_call_count,last_seen=excluded.last_seen",
            params![sid,model,delta.task,counts[0],counts[1],counts[2],counts[3],counts[4],counts[5],now])?;
    }
    Ok(())
}
pub fn worker_usage(db: &Connection, sid: &str, p: &Value, aux: bool) -> Result<()> {
    let count = |k: &str| match p.get(k) {
        None => Ok(if aux && k == "api_call_count" { 1 } else { 0 }),
        Some(v) => v.as_i64().ok_or(Error::InvalidQuery),
    };
    let tokens = TokenCounts {
        input_tokens: count("input_tokens")?,
        output_tokens: count("output_tokens")?,
        cache_read_tokens: count("cache_read_tokens")?,
        cache_write_tokens: count("cache_write_tokens")?,
        reasoning_tokens: count("reasoning_tokens")?,
    };
    let delta = UsageDelta {
        tokens,
        api_call_count: count("api_call_count")?,
        task: p["task"].as_str().unwrap_or_default().to_owned(),
        source: p["source"].as_str().map(str::to_owned),
        prompt_cache_clock: p["prompt_cache_clock"].as_str().map(str::to_owned),
    };
    update_token_counts(
        db,
        sid,
        &delta,
        p["model"].as_str(),
        p["absolute"] == true,
        aux,
    )
}
pub fn prompt_cache_generation(db: &Connection, sid: &str) -> Result<i64> {
    db.query_row("SELECT COUNT(*) FROM messages WHERE session_id=? AND json_extract(body,'$.active')=0 AND json_extract(body,'$.compacted')=1",[sid],|r|r.get(0))
}
pub fn get_prompt_cache_clock(
    db: &Connection,
    sid: &str,
) -> Result<Option<PromptCacheClockRecord>> {
    db.query_row("SELECT s.prompt_cache_clock,CASE WHEN s.cache_read_tokens+s.cache_write_tokens>0 THEN
        (SELECT max(json_extract(m.body,'$.timestamp')) FROM messages m WHERE m.session_id=s.id AND json_extract(m.body,'$.role')='assistant' AND coalesce(json_extract(m.body,'$.active'),1)=1) END,
        (SELECT count(*) FROM messages m WHERE m.session_id=s.id AND json_extract(m.body,'$.active')=0 AND json_extract(m.body,'$.compacted')=1)
        FROM sessions s WHERE id=?",[sid],|r|Ok(PromptCacheClockRecord{clock:r.get(0)?,last_assistant_at:r.get(1)?,generation:r.get(2)?})).optional()
}
pub fn usage_totals(db: &Connection, q: &UsageTotalsQuery) -> Result<UsageTotals> {
    q.validate().map_err(|_| Error::InvalidQuery)?;
    db.query_row("SELECT coalesce(sum(input_tokens+output_tokens),0) FROM sessions WHERE parent_session_id IS NULL AND row_count>=? AND (? OR coalesce(archived,0)=0)",params![q.min_message_count,q.include_archived],|r|Ok(UsageTotals{tokens:r.get(0)?}))
}
pub fn auxiliary_usage_by_task(
    db: &Connection,
    sid: &str,
) -> Result<HashMap<String, AuxiliaryTaskUsage>> {
    let mut stmt=db.prepare("WITH RECURSIVE chain(id) AS (
        SELECT ?1 UNION SELECT p.id FROM sessions c JOIN sessions p ON c.parent_session_id=p.id JOIN chain x ON c.id=x.id
        WHERE p.end_reason='compression' AND json_extract(c.model_config,'$._branched_from') IS NULL AND json_extract(c.model_config,'$._delegate_from') IS NULL AND json_extract(c.model_config,'$._reset_from') IS NULL)
        SELECT task,sum(api_call_count),sum(input_tokens),sum(output_tokens),sum(cache_read_tokens),sum(cache_write_tokens),sum(reasoning_tokens)
        FROM session_model_usage WHERE session_id IN (SELECT id FROM chain) AND task!='' GROUP BY task")?;
    let rows = stmt.query_map([sid], |r| {
        let task: String = r.get(0)?;
        Ok((
            task.clone(),
            AuxiliaryTaskUsage {
                task,
                api_call_count: r.get(1)?,
                tokens: TokenCounts {
                    input_tokens: r.get(2)?,
                    output_tokens: r.get(3)?,
                    cache_read_tokens: r.get(4)?,
                    cache_write_tokens: r.get(5)?,
                    reasoning_tokens: r.get(6)?,
                },
            },
        ))
    })?;
    rows.collect()
}

pub const ORDERED_MODEL_USAGE_FIELDS: &[&str] = &[
    "model",
    "billing_provider",
    "billing_base_url",
    "billing_mode",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "estimated_cost_usd",
    "actual_cost_usd",
    "cost_status",
    "cost_source",
    "api_call_count",
];

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        api_call_count || 0,
        model,
    }
    Sess {
        model || "unknown",
    }
}

crate::native::inputs::required! {
    Row {
        task,
    }
}

crate::native::inputs::edits! {
    Values {
        pop_holder remove ["holder"],
        pop_session_id remove ["session_id"],
        pop_source remove ["source"],
    }
}

crate::native::inputs::assign! {
    Usage {
        set_api_call_count ["api_call_count"],
    }
}
