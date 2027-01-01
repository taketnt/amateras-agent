//! Typed query results. Native iteration does not contend on a Python GIL.
//! Chunked reads are available explicitly for expensive per-row crossings.
use rusqlite::{
    params_from_iter,
    types::{Value, ValueRef},
    Connection, Error, Result, Statement,
};
use serde_json::Value as Json;
pub const CHUNK_ROWS: usize = 50;
pub const CHUNK_BYTES: usize = 64 * 1024;
pub fn worth_asking_again(waits: usize, waited: f64, worked: f64) -> bool {
    waits >= 4 && waited >= 4.0 * worked
}
#[derive(Debug, PartialEq)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}
fn read(stmt: &mut Statement<'_>, params: &[Value]) -> Result<Rows> {
    let columns = stmt
        .column_names()
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    let mut rows = Vec::new();
    let mut cursor = stmt.query(params_from_iter(params))?;
    while let Some(row) = cursor.next()? {
        let mut cells = Vec::with_capacity(columns.len());
        for i in 0..columns.len() {
            cells.push(match row.get_ref(i)? {
                ValueRef::Text(raw) => Value::Text(
                    std::str::from_utf8(raw)
                        .map_err(Error::Utf8Error)?
                        .to_owned(),
                ),
                v => v.into(),
            });
        }
        rows.push(cells);
    }
    Ok(Rows { columns, rows })
}
pub fn fetch_rows(db: &Connection, sql: &str, params: &[Value]) -> Result<Rows> {
    read(&mut db.prepare(sql)?, params)
}
pub fn wrapper(width: usize, chunk_rows: usize, chunk_bytes: usize) -> Option<(String, String)> {
    if width == 0 || width > 2000 || chunk_rows == 0 || chunk_bytes == 0 {
        return None;
    }
    let names = (0..width).map(|i| format!("c{i}")).collect::<Vec<_>>();
    let size = names
        .iter()
        .map(|n| format!("ifnull(octet_length({n}),0)"))
        .collect::<Vec<_>>()
        .join("+");
    let cells=names.iter().map(|n|format!("CASE typeof({n}) WHEN 'real' THEN json(printf('%!.17g',{n})) WHEN 'blob' THEN json_object('blob',hex({n})) ELSE {n} END")).collect::<Vec<_>>().join(",");
    Some((format!("WITH listed({}) AS MATERIALIZED (",names.join(",")),format!("\n), numbered AS (SELECT row_number() OVER () AS position, sum({size}) OVER (ROWS UNBOUNDED PRECEDING) AS bytes,* FROM listed)
        SELECT json_group_array(json_array(position,{cells})),(position-1)/{chunk_rows}+bytes/{chunk_bytes} AS chunk
        FROM numbered GROUP BY chunk ORDER BY chunk")))
}
fn decode(v: &Json) -> Option<Value> {
    match v {
        Json::Null => Some(Value::Null),
        Json::String(s) => Some(Value::Text(s.clone())),
        Json::Number(n) => n
            .as_i64()
            .map(Value::Integer)
            .or_else(|| n.as_f64().map(Value::Real)),
        Json::Object(o) => {
            let s = o.get("blob")?.as_str()?;
            if !s.is_ascii() || s.len() % 2 != 0 {
                return None;
            }
            let bytes = (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
                .collect::<Option<Vec<u8>>>()?;
            Some(Value::Blob(bytes))
        }
        _ => None,
    }
}
fn chunked(db: &Connection, sql: &str, params: &[Value], columns: Vec<String>) -> Option<Rows> {
    let (start, end) = wrapper(columns.len(), CHUNK_ROWS, CHUNK_BYTES)?;
    let mut stmt = db
        .prepare(&format!(
            "{start}{}{end}",
            sql.trim_end().trim_end_matches(';')
        ))
        .ok()?;
    let mut chunks = stmt.query(params_from_iter(params)).ok()?;
    let mut rows = Vec::new();
    while let Some(row) = chunks.next().ok()? {
        let mut values: Vec<Vec<Json>> =
            serde_json::from_str(&row.get::<_, String>(0).ok()?).ok()?;
        values.sort_by_key(|v| v.first().and_then(Json::as_u64));
        for v in values {
            if v.len() != columns.len() + 1 || v.first()?.as_u64()? != rows.len() as u64 + 1 {
                return None;
            }
            rows.push(v[1..].iter().map(decode).collect::<Option<Vec<Value>>>()?);
        }
    }
    Some(Rows { columns, rows })
}
/// For deterministic SELECTs only. Fall back to native iteration on old SQLite
/// versions, invalid JSON, unsupported widths or unrepresentable cells.
pub fn fetch_chunked(db: &Connection, sql: &str, params: &[Value]) -> Result<Rows> {
    let mut stmt = db.prepare(sql)?;
    if !stmt.readonly() {
        return Err(Error::InvalidQuery);
    }
    let columns = stmt.column_names().into_iter().map(String::from).collect();
    if let Some(result) = chunked(db, sql, params, columns) {
        return Ok(result);
    }
    read(&mut stmt, params)
}

pub const WAIT_S: f64 = 0.003;
pub const WAITED_PER_WORK: usize = 4;

crate::native::inputs::required! {
    Cell {
        blob,
    }
}
