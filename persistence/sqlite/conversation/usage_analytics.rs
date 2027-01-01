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

/// Query results from one read transaction. Do not expose raw session rows
/// or message bodies to HTTP callers.
#[derive(Default)]
pub struct WebUsage {
    pub daily: Vec<Value>,
    pub by_model: Vec<Value>,
    pub routes: Vec<Value>,
    pub tools_by_route: Vec<Value>,
    pub auxiliary: Vec<Value>,
    pub totals: Value,
    pub breakdown: Value,
}
fn column_names(db: &Connection, table: &str) -> Result<std::collections::HashSet<String>> {
    let mut stmt = db.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let rows = stmt.query_map([table], |row| row.get(0))?;
    rows.collect()
}
impl SQLiteUsageAnalytics<'_> {
    /// The local schema predates provider and cost accounting in some
    /// installations. Select only fixed column names and never migrate on read.
    pub fn web_usage(&self, since: f64, models: bool) -> Result<WebUsage> {
        let sessions = column_names(self.db, "sessions")?;
        let usage = column_names(self.db, "session_model_usage")?;
        let field = |name: &str, default: &str| {
            if sessions.contains(name) {
                name.to_owned()
            } else {
                default.to_owned()
            }
        };
        let mut source = String::from("SELECT id,started_at,model");
        for (name, default) in [
            ("input_tokens", "0"),
            ("output_tokens", "0"),
            ("reasoning_tokens", "0"),
            ("cache_read_tokens", "0"),
            ("tool_call_count", "0"),
            ("api_call_count", "0"),
            ("billing_provider", "''"),
            ("estimated_cost_usd", "0"),
            ("actual_cost_usd", "0"),
        ] {
            source.push_str(&format!(",{} AS {name}", field(name, default)));
        }
        source.push_str(" FROM sessions WHERE started_at>?1");
        let mut result = self.web_summary(&source, since, None, models)?;
        if usage.contains("task") {
            let opt = |key: &str, fallback: &str| {
                if usage.contains(key) {
                    format!("u.{key}")
                } else {
                    fallback.into()
                }
            };
            let by_route=format!("SELECT u.model,coalesce({},'') AS billing_provider,
               u.task,sum(u.input_tokens) input_tokens,sum(u.output_tokens) output_tokens,
               sum({}) cache_read_tokens,sum({}) reasoning_tokens,
               coalesce(sum({}),0) estimated_cost,coalesce(sum({}),0) actual_cost,
               count(distinct u.session_id) sessions,coalesce(sum({}),0) api_calls,max({}) last_used_at
               FROM session_model_usage u JOIN sessions s ON s.id=u.session_id
               WHERE s.started_at>?1 AND ",opt("billing_provider","''"),opt("cache_read_tokens","0"),
               opt("reasoning_tokens","0"),opt("estimated_cost_usd","0"),opt("actual_cost_usd","0"),
               opt("api_call_count","0"),opt("last_seen","s.started_at"));
            let group =
                " GROUP BY 1,2,3 ORDER BY sum(u.input_tokens)+sum(u.output_tokens) DESC,1,2,3";
            result.auxiliary =
                self.web_rows(&format!("{by_route}u.task!=''{group}"), since, None)?;
            if models {
                let calls = self.web_rows(
                    &format!("{by_route}u.task='' AND u.model!=''{group}"),
                    since,
                    None,
                )?;
                if !calls.is_empty() {
                    result.tools_by_route = std::mem::replace(&mut result.routes, calls);
                }
            }
        }
        if !models && column_names(self.db, "messages")?.contains("body") {
            let mut breakdown = crate::agent::insights::UsageBreakdown::default();
            let mut stmt=self.db.prepare("SELECT m.session_id,m.body FROM messages m
                JOIN sessions s ON s.id=m.session_id WHERE s.started_at>=?1
                AND (instr(m.body,'tool_calls')>0 OR instr(m.body,'tool_name')>0 OR instr(m.body,'name')>0)
                ORDER BY m.session_id")?;
            let mut rows = stmt.query([since])?;
            while let Some(row) = rows.next()? {
                if let Ok(doc) = serde_json::from_slice(
                    row.get_ref(1)?
                        .as_bytes()
                        .map_err(|_| Error::InvalidQuery)?,
                ) {
                    breakdown.push(
                        row.get_ref(0)?.as_str().map_err(|_| Error::InvalidQuery)?,
                        &doc,
                    );
                }
            }
            result.breakdown = breakdown.finish();
        }
        Ok(result)
    }

    pub(crate) fn gateway_usage(&self, scope: &str, since: f64, models: bool) -> Result<WebUsage> {
        // A local API listener has its own scoped, denormalized transcript
        // store. Select counters from live documents only.
        let source="SELECT id,json_extract(doc,'$.started_at') started_at,
            coalesce(nullif(json_extract(doc,'$.model'),''),'amateras') model,
            'stdio' billing_provider,0 estimated_cost_usd,0 actual_cost_usd,
            coalesce(json_extract(doc,'$.input_tokens'),0) input_tokens,
            coalesce(json_extract(doc,'$.output_tokens'),0) output_tokens,
            coalesce(json_extract(doc,'$.cache_read_tokens'),0) cache_read_tokens,
            coalesce(json_extract(doc,'$.reasoning_tokens'),0) reasoning_tokens,
            coalesce(json_extract(doc,'$.tool_call_count'),0) tool_call_count,
            coalesce(json_extract(doc,'$.api_call_count'),0) api_call_count
            FROM api_sessions WHERE scope=?2 AND doc IS NOT NULL AND json_extract(doc,'$.started_at')>?1";
        self.web_summary(source, since, Some(scope), models)
    }

    fn web_rows(&self, sql: &str, since: f64, scope: Option<&str>) -> Result<Vec<Value>> {
        Ok(self
            .rows(sql, since, scope.map(str::to_owned))?
            .into_iter()
            .map(|m| Value::Object(m.into_iter().collect()))
            .collect())
    }

    fn web_summary(
        &self,
        source: &str,
        since: f64,
        scope: Option<&str>,
        models: bool,
    ) -> Result<WebUsage> {
        let query = |select: &str| {
            self.web_rows(&format!("WITH recent AS ({source}) {select}"), since, scope)
        };
        let filter = if models {
            " WHERE model IS NOT NULL AND model!=''"
        } else {
            ""
        };
        let totals=query(&format!("SELECT sum(input_tokens) total_input,sum(output_tokens) total_output,
                sum(cache_read_tokens) total_cache_read,sum(reasoning_tokens) total_reasoning,
                coalesce(sum(estimated_cost_usd),0) total_estimated_cost,coalesce(sum(actual_cost_usd),0) total_actual_cost,
                count(*) total_sessions,sum(coalesce(api_call_count,0)) total_api_calls FROM recent{filter}"))?
                .pop().ok_or(Error::QueryReturnedNoRows)?;
        let mut report = WebUsage {
            totals,
            breakdown: crate::agent::insights::UsageBreakdown::default().finish(),
            ..WebUsage::default()
        };
        if models {
            report.routes=query("SELECT model,coalesce(billing_provider,'') billing_provider,
                sum(input_tokens) input_tokens,sum(output_tokens) output_tokens,
                sum(cache_read_tokens) cache_read_tokens,sum(reasoning_tokens) reasoning_tokens,
                coalesce(sum(estimated_cost_usd),0) estimated_cost,coalesce(sum(actual_cost_usd),0) actual_cost,
                count(*) sessions,sum(coalesce(api_call_count,0)) api_calls,sum(coalesce(tool_call_count,0)) tool_calls,
                max(started_at) last_used_at FROM recent WHERE model IS NOT NULL AND model!=''
                GROUP BY 1,2 ORDER BY sum(input_tokens)+sum(output_tokens) DESC,1,2")?;
        } else {
            report.daily=query("SELECT date(started_at,'unixepoch','localtime') day,sum(input_tokens) input_tokens,
              sum(output_tokens) output_tokens,sum(cache_read_tokens) cache_read_tokens,sum(reasoning_tokens) reasoning_tokens,
              coalesce(sum(estimated_cost_usd),0) estimated_cost,coalesce(sum(actual_cost_usd),0) actual_cost,
              count(*) sessions,sum(coalesce(api_call_count,0)) api_calls FROM recent GROUP BY day ORDER BY day")?;
            report.by_model=query("SELECT model,sum(input_tokens) input_tokens,sum(output_tokens) output_tokens,
              coalesce(sum(estimated_cost_usd),0) estimated_cost,count(*) sessions,sum(coalesce(api_call_count,0)) api_calls
              FROM recent WHERE model IS NOT NULL GROUP BY model ORDER BY sum(input_tokens)+sum(output_tokens) DESC,model")?;
        }
        Ok(report)
    }
}
