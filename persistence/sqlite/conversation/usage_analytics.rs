use crate::persistence::conversation::usage::UsageAnalytics;
use rusqlite::{params, types::ValueRef, Connection, Error, Result};
use serde_json::{json, Value};
use std::collections::HashMap;

type Data = HashMap<String, Value>;
pub struct SQLiteUsageAnalytics<'a> {
    db: &'a Connection,
}
impl<'a> SQLiteUsageAnalytics<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Self { db }
    }
    fn rows(&self, sql: &str, since: f64, source: Option<String>) -> Result<Vec<Data>> {
        if !since.is_finite() {
            return Err(Error::InvalidQuery);
        }
        let sql = sql.replace(
            "{scope}",
            "(?2 IS NULL OR s.source=?2 OR (s.source='local' AND s.created_source=?2))",
        );
        let mut stmt = self.db.prepare(&sql)?;
        let read = |r: &rusqlite::Row<'_>| -> Result<Data> {
            let mut out = Data::new();
            for (i, k) in r.as_ref().column_names().into_iter().enumerate() {
                let v = match r.get_ref(i)? {
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(n) => json!(n),
                    ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                    _ => Value::Null,
                };
                out.insert(k.into(), v);
            }
            Ok(out)
        };
        if stmt.parameter_count() == 2 {
            stmt.query_map(params![since, source], read)?.collect()
        } else {
            stmt.query_map([since], read)?.collect()
        }
    }
}
impl UsageAnalytics for SQLiteUsageAnalytics<'_> {
    type Error = Error;
    fn daily_usage(&self, t: f64) -> Result<Vec<Data>> {
        self.rows("SELECT date(started_at,'unixepoch','localtime') day,sum(input_tokens) input_tokens,sum(output_tokens) output_tokens,sum(cache_read_tokens) cache_read_tokens,sum(reasoning_tokens) reasoning_tokens,count(*) sessions,sum(api_call_count) api_calls FROM sessions WHERE started_at>? GROUP BY day ORDER BY day",t,None)
    }
    fn session_usage_by_model(&self, t: f64) -> Result<Vec<Data>> {
        self.rows("SELECT model,sum(input_tokens) input_tokens,sum(output_tokens) output_tokens,count(*) sessions,sum(api_call_count) api_calls FROM sessions WHERE started_at>? AND model IS NOT NULL GROUP BY model ORDER BY sum(input_tokens+output_tokens) DESC",t,None)
    }
    fn session_usage_totals(&self, t: f64, models: bool) -> Result<Data> {
        let filter = if models {
            " AND model IS NOT NULL AND model!=''"
        } else {
            ""
        };
        self.rows(&format!("SELECT sum(input_tokens) total_input,sum(output_tokens) total_output,sum(cache_read_tokens) total_cache_read,sum(reasoning_tokens) total_reasoning,count(*) total_sessions,sum(api_call_count) total_api_calls FROM sessions WHERE started_at>?{filter}"),t,None)?.pop().ok_or(Error::QueryReturnedNoRows)
    }
    fn auxiliary_usage_by_model_task(&self, t: f64) -> Result<Vec<Data>> {
        self.rows("SELECT u.model,u.task,sum(u.input_tokens) input_tokens,sum(u.output_tokens) output_tokens,sum(u.cache_read_tokens) cache_read_tokens,sum(u.reasoning_tokens) reasoning_tokens,count(distinct u.session_id) sessions,sum(u.api_call_count) api_calls,max(u.last_seen) last_used_at FROM session_model_usage u JOIN sessions s ON s.id=u.session_id WHERE s.started_at>? AND u.task!='' GROUP BY u.model,u.task ORDER BY sum(u.input_tokens+u.output_tokens) DESC",t,None)
    }
    fn insight_sessions(&self, t: f64, source: Option<String>) -> Result<Vec<Data>> {
        self.rows("SELECT s.id,s.source,s.model,s.started_at,s.ended_at,s.row_count message_count,
            (SELECT coalesce(sum(json_array_length(m.body,'$.tool_calls')),0) FROM messages m WHERE m.session_id=s.id AND json_extract(m.body,'$.role')='assistant') tool_call_count,
            s.input_tokens,s.output_tokens,s.cache_read_tokens,s.cache_write_tokens,s.api_call_count FROM sessions s WHERE s.started_at>=? AND {scope} ORDER BY started_at DESC",t,source)
    }
    fn insight_tool_result_counts(&self, t: f64, source: Option<String>) -> Result<Vec<Data>> {
        self.rows("SELECT m.session_id,coalesce(json_extract(m.body,'$.tool_name'),json_extract(m.body,'$.name')) tool_name,count(*) count FROM messages m JOIN sessions s ON s.id=m.session_id WHERE s.started_at>=? AND {scope} AND json_extract(m.body,'$.role')='tool' AND tool_name IS NOT NULL GROUP BY m.session_id,tool_name",t,source)
    }
    fn insight_tool_call_payloads(&self, t: f64, source: Option<String>) -> Result<Vec<Data>> {
        self.rows("SELECT m.session_id,json_extract(m.body,'$.tool_calls') tool_calls FROM messages m JOIN sessions s ON s.id=m.session_id WHERE s.started_at>=? AND {scope} AND json_extract(m.body,'$.role')='assistant' AND tool_calls IS NOT NULL",t,source)
    }
    fn insight_skill_call_payloads(&self, t: f64, source: Option<String>) -> Result<Vec<Data>> {
        self.rows("SELECT json_extract(m.body,'$.tool_calls') tool_calls,json_extract(m.body,'$.timestamp') timestamp FROM messages m JOIN sessions s ON s.id=m.session_id WHERE s.started_at>=? AND {scope} AND json_extract(m.body,'$.role')='assistant' AND (instr(tool_calls,'skill_view')>0 OR instr(tool_calls,'skill_manage')>0)",t,source)
    }
    fn insight_message_stats(&self, t: f64, source: Option<String>) -> Result<Data> {
        self.rows("SELECT count(*) total_messages,sum(json_extract(m.body,'$.role')='user') user_messages,sum(json_extract(m.body,'$.role')='assistant') assistant_messages,sum(json_extract(m.body,'$.role')='tool') tool_messages FROM messages m JOIN sessions s ON s.id=m.session_id WHERE s.started_at>=? AND {scope}",t,source)?.pop().ok_or(Error::QueryReturnedNoRows)
    }
    fn insight_model_usage(&self, t: f64, source: Option<String>) -> Result<Vec<Data>> {
        self.rows("SELECT u.session_id,u.model,u.api_call_count,u.input_tokens,u.output_tokens,u.cache_read_tokens,u.cache_write_tokens,u.reasoning_tokens FROM session_model_usage u JOIN sessions s ON s.id=u.session_id WHERE s.started_at>=? AND {scope}",t,source)
    }
}
