use super::{
    sql_common::{in_one_read, resume_lineage_ids},
    tool_preview::{read_plain_rows_with_preview, Page},
    uid_projection::{id, stored_rows},
};
use crate::persistence::{
    conversation::messages::{TranscriptCursor, TranscriptRead, TranscriptView},
    core::identity::{MessageId, SessionId},
};
use rusqlite::{params, Connection, Error::InvalidQuery, Result};
use serde_json::Value;

pub struct TranscriptPage {
    pub rows: Vec<Value>,
    pub has_more: bool,
    pub next_cursor: Option<TranscriptCursor>,
}
fn validate(read: &TranscriptRead, ids: &[String]) -> Result<()> {
    if read.offset < 0
        || read.tool_preview_chars.is_some_and(|n| n <= 0)
        || read.after_id.is_some()
            && (read.latest
                || read.offset != 0
                || read.view != TranscriptView::Active
                || read.include_lineage
                || read.before_cursor.is_some())
    {
        return Err(InvalidQuery);
    }
    if let Some(c) = &read.before_cursor {
        c.validate().map_err(|_| InvalidQuery)?;
        if c.view != read.view
            || !c.matches_lineage(&ids.iter().cloned().map(SessionId).collect::<Vec<_>>())
        {
            return Err(InvalidQuery);
        }
    }
    Ok(())
}

fn read_plain(
    db: &Connection,
    sid: &str,
    read: &TranscriptRead,
    limit: Option<usize>,
) -> Result<Vec<Value>> {
    let page = Page {
        latest: read.latest,
        active_only: read.view == TranscriptView::Active,
        after_id: read.after_id.as_ref().map(|v| v.0),
        before_id: read.before_cursor.as_ref().map(|c| c.durable_id.0),
        limit,
        offset: read.offset as usize,
    };
    if let Some(n) = read.tool_preview_chars {
        let extra = read
            .extra_whole_tool_names
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        return read_plain_rows_with_preview(db, sid, &page, n as usize, &extra);
    }
    let order = if page.latest { "DESC" } else { "ASC" };
    let mut q = db.prepare(&format!(
        "SELECT rowid,body FROM messages WHERE session_id=?1
        AND (?2 IS NULL OR rowid>?2) AND (?3 IS NULL OR rowid<?3)
        AND (?4=0 OR coalesce(json_extract(body,'$.active'),1)=1)
        ORDER BY rowid {order} LIMIT ?5 OFFSET ?6"
    ))?;
    let rows = q.query_map(
        params![
            sid,
            page.after_id,
            page.before_id,
            page.active_only,
            limit.map_or(-1, |n| i64::try_from(n).unwrap_or(i64::MAX)),
            read.offset
        ],
        |r| {
            let mut row: Value =
                serde_json::from_str(&r.get::<_, String>(1)?).map_err(|_| InvalidQuery)?;
            if !row.is_object() {
                return Err(InvalidQuery);
            }
            row["_row_id"] = r.get::<_, i64>(0)?.into();
            Ok(row)
        },
    )?;
    rows.collect()
}

pub fn get_messages_page(
    db: &Connection,
    session_id: &str,
    read: &TranscriptRead,
) -> Result<TranscriptPage> {
    in_one_read(db, |db| {
        let ids = if read.include_lineage {
            resume_lineage_ids(db, session_id)?
        } else {
            vec![session_id.to_owned()]
        };
        validate(read, &ids)?;
        let limit = read.limit.and_then(|n| usize::try_from(n).ok());
        if limit == Some(0) {
            return Ok(TranscriptPage {
                rows: vec![],
                has_more: false,
                next_cursor: None,
            });
        }
        if read.view == TranscriptView::Display
            || ids.len() > 1 && read.view == TranscriptView::Active
        {
            let set =
                super::lineage_tail::lineage_rows(db, &ids, read.view == TranscriptView::Display)?;
            let before = read
                .before_cursor
                .as_ref()
                .map(|c| (c.position, c.durable_id.0));
            let (slice, has_more) = super::lineage_tail::slice_lineage_rows(
                &set,
                limit,
                read.offset as usize,
                read.latest,
                before,
            );
            let next_cursor = if read.latest && has_more {
                let first = slice.first().and_then(id).ok_or(InvalidQuery)?;
                let pos = set.sort_positions.get(&first).copied().unwrap_or(first);
                let durable = set.first_ids.get(&first).copied().unwrap_or(first);
                Some(
                    TranscriptCursor::for_lineage(pos, MessageId(durable), read.view, &ids[0])
                        .map_err(|_| InvalidQuery)?,
                )
            } else {
                None
            };
            let mut rows = slice.to_vec();
            if let Some(chars) = read.tool_preview_chars {
                let extra = read
                    .extra_whole_tool_names
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>();
                super::legacy_display::apply_preview(db, &mut rows, Some(chars as usize), &extra)?;
            }
            return Ok(TranscriptPage {
                rows,
                has_more,
                next_cursor,
            });
        }
        let probe = limit.map(|n| n.saturating_add(1));
        let mut rows = if ids.len() == 1 && read.view != TranscriptView::Display {
            read_plain(db, session_id, read, probe)?
        } else {
            let mut all = vec![];
            for sid in &ids {
                let mut segment = stored_rows(db, sid)?;
                if let Some(chars) = read.tool_preview_chars {
                    let selected = segment.iter().filter_map(id).collect::<Vec<_>>();
                    let extra = read
                        .extra_whole_tool_names
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>();
                    let preview = super::tool_preview::fetch_rows_by_ids_with_preview(
                        db,
                        sid,
                        &selected,
                        chars as usize,
                        &extra,
                    )?;
                    let mapped = preview
                        .iter()
                        .filter_map(|row| Some((id(row)?, row)))
                        .collect::<std::collections::HashMap<_, _>>();
                    for row in &mut segment {
                        if let Some(part) = id(row)
                            .and_then(|k| mapped.get(&k))
                            .filter(|p| p["_content_truncated"] == true)
                        {
                            for k in [
                                "content",
                                "_content_truncated",
                                "_content_bytes",
                                "_content_chars",
                            ] {
                                row[k] = part[k].clone();
                            }
                        }
                    }
                }
                all.extend(segment);
            }
            if let Some(c) = &read.before_cursor {
                let i = all
                    .iter()
                    .position(|r| id(r) == Some(c.durable_id.0))
                    .ok_or(InvalidQuery)?;
                all.truncate(i);
            }
            if read.latest {
                all.reverse();
            }
            all.into_iter()
                .skip(read.offset as usize)
                .take(probe.unwrap_or(usize::MAX))
                .collect()
        };
        let has_more = limit.is_some_and(|n| rows.len() > n);
        if has_more {
            rows.pop();
        }
        if read.latest {
            rows.reverse();
        }
        let next_cursor = if read.latest && has_more {
            let first = rows.first().and_then(id).ok_or(InvalidQuery)?;
            Some(
                TranscriptCursor::for_lineage(first, MessageId(first), read.view, &ids[0])
                    .map_err(|_| InvalidQuery)?,
            )
        } else {
            None
        };
        Ok(TranscriptPage {
            rows,
            has_more,
            next_cursor,
        })
    })
}

crate::native::inputs::required! {
    Oldest {
        display_order,
        id,
    }
    Row {
        id,
    }
}
