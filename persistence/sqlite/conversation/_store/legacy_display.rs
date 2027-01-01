//! Display paging without requiring a persisted display index.
use super::{
    lineage_tail::{lineage_rows, slice_lineage_rows},
    sql_common::in_one_read,
    tool_preview::fetch_rows_by_ids_with_preview,
    uid_projection::id,
};
use rusqlite::{Connection, Result};
use serde_json::Value;
use std::collections::HashMap;

pub(crate) fn apply_preview(
    db: &Connection,
    page: &mut [Value],
    chars: Option<usize>,
    extra: &[String],
) -> Result<()> {
    let Some(n) = chars else {
        return Ok(());
    };
    if n == 0 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut ids: HashMap<String, Vec<i64>> = HashMap::new();
    for r in page.iter() {
        if let (Some(sid), Some(k)) = (r["session_id"].as_str(), id(r)) {
            ids.entry(sid.into()).or_default().push(k);
        }
    }
    let mut preview = HashMap::new();
    for (sid, keys) in ids {
        for p in fetch_rows_by_ids_with_preview(db, &sid, &keys, n, extra)? {
            if p["_content_truncated"] == true {
                if let Some(k) = id(&p) {
                    preview.insert(k, p);
                }
            }
        }
    }
    for r in page {
        if let Some(p) = id(r).and_then(|k| preview.get(&k)) {
            for key in [
                "content",
                "_content_truncated",
                "_content_chars",
                "_content_bytes",
            ] {
                r[key] = p[key].clone();
            }
        }
    }
    Ok(())
}

pub struct DisplayPage {
    pub rows: Vec<Value>,
    pub has_more: bool,
    pub cursor_key: Option<(i64, i64)>,
}

pub fn legacy_display_page_with_cursor(
    db: &Connection,
    sid: &str,
    limit: Option<usize>,
    offset: usize,
    latest: bool,
    before: Option<(i64, i64)>,
    preview: (Option<usize>, &[String]),
) -> Result<DisplayPage> {
    let (chars, extra) = preview;
    in_one_read(db, |db| {
        let all = lineage_rows(db, &[sid.to_owned()], true)?;
        let (slice, has_more) = slice_lineage_rows(&all, limit, offset, latest, before);
        let mut rows = slice.to_vec();
        let cursor_key = if latest && has_more {
            rows.first().and_then(id).map(|k| {
                let first = all.first_ids.get(&k).copied().unwrap_or(k);
                (first, first)
            })
        } else {
            None
        };
        apply_preview(db, &mut rows, chars, extra)?;
        Ok(DisplayPage {
            rows,
            has_more,
            cursor_key,
        })
    })
}

crate::native::inputs::required! {
    Row {
        active,
        id,
        message_uid,
    }
}
