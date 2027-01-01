//! Slice oversized tool output inside SQLite. Never persist a preview.
use crate::persistence::conversation::messages::{
    GENERIC_LARGE_TEXT_TOOL_NAMES, WHOLE_CARD_TOOL_NAMES,
};
use rusqlite::{params, Connection, OptionalExtension, Result, Transaction};
use serde_json::{json, Value};

type Envelope = (
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);
const FAMILIES: &[Envelope] = &[
    (
        &["terminal", "execute_code"],
        &["output", "stdout", "stderr"],
        &[
            "exit_code",
            "success",
            "ok",
            "status",
            "duration_s",
            "duration_seconds",
        ],
    ),
    (
        &["read_file"],
        &["content"],
        &[
            "total_lines",
            "file_size",
            "path",
            "truncated",
            "next_offset",
            "is_binary",
        ],
    ),
    (
        &["search_files", "browser_snapshot"],
        &["matches_text", "snapshot"],
        &["total_count", "count", "truncated", "url", "title"],
    ),
];

fn preview_sql() -> String {
    let mut sql = String::from("CASE ");
    for &(names, keys, scalar) in FAMILIES {
        let names = names
            .iter()
            .map(|n| format!("'{n}'"))
            .collect::<Vec<_>>()
            .join(",");
        let has_body = keys
            .iter()
            .map(|k| format!("json_type(content,'$.{k}')='text'"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut pairs = Vec::new();
        for &k in keys {
            let cap = match k {
                "stdout" => {
                    "CASE WHEN json_type(content,'$.stderr')='text' THEN max(?5/2,1) ELSE ?5 END"
                }
                "stderr" => {
                    "CASE WHEN json_type(content,'$.stdout')='text' THEN max(?5/2,1) ELSE ?5 END"
                }
                _ => "?5",
            };
            pairs.push(format!("'{k}',CASE WHEN json_type(content,'$.{k}')='text' THEN substr(json_extract(content,'$.{k}'),1,{cap}) END"));
        }
        for k in std::iter::once("error").chain(scalar.iter().copied()) {
            let cap = if k == "error" { "?5" } else { "256" };
            pairs.push(format!("'{k}',CASE json_type(content,'$.{k}') WHEN 'true' THEN json('true') WHEN 'false' THEN json('false')
                WHEN 'integer' THEN json_extract(content,'$.{k}') WHEN 'real' THEN json_extract(content,'$.{k}')
                WHEN 'text' THEN substr(json_extract(content,'$.{k}'),1,{cap}) END"));
        }
        sql.push_str(&format!("WHEN name IN ({names}) AND json_valid(content) AND substr(ltrim(content),1,1)='{{'
            THEN CASE WHEN ({has_body}) THEN json_patch('{{}}',json_object({})) ELSE substr(content,1,?5) END ",pairs.join(",")));
    }
    sql.push_str("ELSE substr(content,1,?5) END");
    sql
}

fn variants(expr: &str) -> String {
    format!(
        "{expr},CASE WHEN instr({expr},'|')>0 THEN substr({expr},1,instr({expr},'|')-1) END,
        CASE WHEN instr({expr},'|')>0 THEN substr({expr},instr({expr},'|')+1) END"
    )
}

/// SQL fragments consist only of fixed column names. All user data is bound separately.
pub fn build_tool_preview_select(latest: bool, active_only: bool) -> String {
    let order = if latest { "DESC" } else { "ASC" };
    let active = if active_only {
        "AND coalesce(json_extract(body,'$.active'),1)=1"
    } else {
        ""
    };
    let call = ["call_id", "id", "response_item_id"]
        .iter()
        .map(|k| variants(&format!("json_extract(tc.value,'$.{k}')")))
        .collect::<Vec<_>>()
        .join(",");
    let result = variants("src.call_id");
    let preview = preview_sql();
    format!("WITH src AS (
        SELECT rowid AS rid,body,seq,json_extract(body,'$.content') AS content,
            coalesce(json_extract(body,'$.tool_name'),'') AS name,json_extract(body,'$.tool_call_id') AS call_id
        FROM messages WHERE session_id=?1 {active}
            AND (?6 IS NULL OR rowid>?6) AND (?7 IS NULL OR rowid<?7)
            AND (?10 IS NULL OR rowid IN (SELECT value FROM json_each(?10)))
        ORDER BY rowid {order} LIMIT ?8 OFFSET ?9
    ), eligible AS (
        SELECT src.*,CASE WHEN json_extract(body,'$.role')='tool' AND json_type(body,'$.content')='text'
            AND length(content)>?5 AND name<>'' AND name NOT IN (SELECT value FROM json_each(?2))
            AND name NOT IN (SELECT value FROM json_each(?3)) AND instr(content,'MEDIA:')=0
            AND NOT (name='terminal' AND call_id IS NOT NULL AND EXISTS (
                SELECT 1 FROM messages a,json_each(a.body,'$.tool_calls') tc
                WHERE a.rowid=(SELECT p.rowid FROM messages p WHERE p.session_id=?1 AND p.seq<src.seq
                    AND json_extract(p.body,'$.role')='assistant' ORDER BY p.seq DESC LIMIT 1)
                AND tc.value LIKE '%-p %chat%-q%Message from%'
                AND CASE WHEN tc.type='object' THEN EXISTS (
                    SELECT 1 FROM json_each(json_array({call})) c JOIN json_each(json_array({result})) r
                    ON c.value=r.value WHERE c.value<>'') ELSE 0 END
            ))
            AND (name IN (SELECT value FROM json_each(?4)) OR NOT EXISTS (
                SELECT 1 FROM messages pm WHERE pm.session_id=?1 AND pm.seq>src.seq AND pm.seq<coalesce((
                    SELECT u.seq FROM messages u WHERE u.session_id=?1 AND u.seq>src.seq AND json_extract(u.body,'$.role')='user'
                    ORDER BY u.seq LIMIT 1),9223372036854775807) AND json_extract(pm.body,'$.role')='assistant'
                    AND instr(json_extract(pm.body,'$.content'),'MEDIA:')>0
            )) THEN 1 ELSE 0 END AS cut FROM src
    ) SELECT rid,CASE WHEN cut THEN json_remove(body,'$.content') ELSE body END,
        CASE WHEN cut THEN {preview} END,CASE WHEN cut THEN length(cast(content AS BLOB)) END,
        CASE WHEN cut THEN length(content) END FROM eligible ORDER BY rid {order}")
}

#[derive(Default)]
pub struct Page {
    pub latest: bool,
    pub active_only: bool,
    pub after_id: Option<i64>,
    pub before_id: Option<i64>,
    pub limit: Option<usize>,
    pub offset: usize,
}

fn read(
    db: &Connection,
    sid: &str,
    page: &Page,
    chars: usize,
    extra: &[String],
    ids: Option<&[i64]>,
) -> Result<Vec<Value>> {
    if chars == 0 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut q = db.prepare(&build_tool_preview_select(page.latest, page.active_only))?;
    let before = if page.after_id.is_some() {
        None
    } else {
        page.before_id
    };
    let limit = page
        .limit
        .map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX));
    let rows = q.query_map(
        params![
            sid,
            json!(extra).to_string(),
            json!(WHOLE_CARD_TOOL_NAMES).to_string(),
            json!(GENERIC_LARGE_TEXT_TOOL_NAMES).to_string(),
            chars,
            page.after_id,
            before,
            limit,
            page.offset,
            ids.map(|v| json!(v).to_string())
        ],
        |r| {
            let mut value: Value = serde_json::from_str(&r.get::<_, String>(1)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            if !value.is_object() {
                return Err(rusqlite::Error::InvalidQuery);
            }
            value["_row_id"] = Value::from(r.get::<_, i64>(0)?);
            if let Some(part) = r.get::<_, Option<String>>(2)? {
                value["content"] = Value::String(part);
                value["_content_truncated"] = Value::Bool(true);
                value["_content_bytes"] = Value::from(r.get::<_, i64>(3)?);
                value["_content_chars"] = Value::from(r.get::<_, i64>(4)?);
            }
            Ok(value)
        },
    )?;
    rows.collect()
}

pub fn read_plain_rows_with_preview(
    db: &Connection,
    sid: &str,
    page: &Page,
    chars: usize,
    extra: &[String],
) -> Result<Vec<Value>> {
    read(db, sid, page, chars, extra, None)
}

pub fn fetch_rows_by_ids_with_preview(
    db: &Connection,
    sid: &str,
    ids: &[i64],
    chars: usize,
    extra: &[String],
) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(900) {
        let rows = read(db, sid, &Page::default(), chars, extra, Some(chunk))?;
        let selected: std::collections::HashMap<_, _> = rows
            .into_iter()
            .filter_map(|r| Some((r["_row_id"].as_i64()?, r)))
            .collect();
        out.extend(chunk.iter().filter_map(|id| selected.get(id).cloned()));
    }
    Ok(out)
}

pub fn get_display_message(
    tx: &Transaction<'_>,
    sid: &str,
    id: i64,
    ancestors: bool,
) -> Result<Option<Value>> {
    if sid.is_empty() || id <= 0 {
        return Ok(None);
    }
    let ids = if ancestors {
        super::detached_results::compression_lineage(tx, sid)?
    } else {
        vec![sid.to_owned()]
    };
    for segment in ids {
        let raw = tx
            .query_row(
                "SELECT body FROM messages WHERE session_id=?1 AND rowid=?2",
                params![segment, id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if let Some(raw) = raw {
            let mut row: Value =
                serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
            if !row.is_object()
                || !super::uid_projection::visible(&row)
                || row["display_kind"] == "hidden"
                || super::uid_projection::flag(&row["display_metadata"]["model_only"])
                || super::uid_projection::flag(&row["_compressed_summary"])
            {
                return Ok(None);
            }
            row["_row_id"] = Value::from(id);
            return Ok(Some(row));
        }
    }
    Ok(None)
}

crate::native::inputs::required! {
    Row {
        id,
    }
}
