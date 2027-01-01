//! User prompt navigation shares one snapshot with its display projection.
use super::{
    legacy_display::apply_preview,
    lineage_tail::lineage_rows,
    sql_common::{in_one_read, resume_lineage_ids},
    uid_projection::{flag, id},
};
use rusqlite::{Connection, Result};
use serde_json::{json, Value};

pub(crate) fn flatten(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().or_else(|| p["text"].as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn prompt_text(r: &Value) -> Option<String> {
    if r["role"] != "user"
        || flag(&r["_compressed_summary"])
        || flag(&r["display_metadata"]["model_only"])
        || flag(&r["display_metadata"]["compaction_inflight_task_restatement"])
        || !matches!(
            r["display_kind"].as_str(),
            None | Some("" | "steer" | "content_refused" | "queued_prompt")
        )
    {
        return None;
    }
    let mut text = flatten(&r["content"]);
    if r["display_kind"] == "steer" {
        let sidecar = flatten(&r["api_content"]);
        if !sidecar.trim().is_empty() {
            text = sidecar;
        }
        if text.starts_with("[OUT-OF-BAND USER MESSAGE") {
            text = text.split_once(']')?.1.trim().to_string();
        }
    }
    let lead = text
        .split_whitespace()
        .take(120)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if lead.is_empty()
        || [
            "[important: background process ",
            "[important: shell hook wake.",
            "[async complete",
            "[async batch complete",
            "[async delegation complete",
            "[async delegation batch complete",
            "a background fan-out of ",
            "a background subagent you dispatched earlier has finished.",
            "[context compaction",
            "[context summary]",
            "[still in progress",
            "continue from the compressed",
            "you've reached the maximum",
            "your previous turn indicated",
            "you just executed tool calls",
        ]
        .iter()
        .any(|p| lead.starts_with(*p))
    {
        return None;
    }
    Some(text)
}

pub(crate) fn preview(text: &str) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= 120 {
        clean
    } else {
        format!(
            "{}…",
            clean.chars().take(119).collect::<String>().trim_end()
        )
    }
}

pub fn get_session_timeline(
    db: &Connection,
    sid: &str,
    limit: usize,
    after_row_id: i64,
) -> Result<Value> {
    in_one_read(db, |db| {
        let set = lineage_rows(db, &resume_lineage_ids(db, sid)?, true)?;
        let entries: Vec<_> = set
            .rows
            .iter()
            .filter_map(|r| {
                let k = id(r)?;
                let text = prompt_text(r)?;
                Some((
                    set.first_ids.get(&k).copied().unwrap_or(k),
                    json!({"row_id":k,"timestamp":r["timestamp"],"preview":preview(&text)}),
                ))
            })
            .collect();
        let start = entries
            .iter()
            .position(|(k, _)| *k == after_row_id)
            .map_or(0, |i| i + 1);
        let end = start.saturating_add(limit).min(entries.len());
        let more = end < entries.len();
        let page: Vec<_> = entries[start..end].iter().map(|(_, row)| row).collect();
        let next = if more && end > start {
            Some(entries[end - 1].0)
        } else {
            None
        };
        Ok(
            json!({"entries":page,"pagination":{"limit":limit,"after_row_id":after_row_id,"returned":page.len(),
            "total":entries.len(),"has_more":more,"next_cursor":next}}),
        )
    })
}

pub fn get_session_messages_around(
    db: &Connection,
    sid: &str,
    row_id: i64,
    limit: usize,
    chars: Option<usize>,
    extra: &[String],
) -> Result<Option<Value>> {
    in_one_read(db, |db| {
        let set = lineage_rows(db, &resume_lineage_ids(db, sid)?, true)?;
        let Some(offset) = set
            .rows
            .iter()
            .position(|r| id(r) == Some(row_id) && prompt_text(r).is_some())
        else {
            return Ok(None);
        };
        let total = set.rows.len();
        let mut page = set.rows[offset..offset.saturating_add(limit).min(total)].to_vec();
        apply_preview(db, &mut page, chars, extra)?;
        Ok(Some(
            json!({"messages":page,"pagination":{"row_id":row_id,"limit":limit,"returned":page.len(),"order":"oldest",
            "offset":offset,"total":total,"has_older":offset>0,"has_newer":offset+page.len()<total}}),
        ))
    })
}

pub fn get_later_prompts(
    db: &Connection,
    sid: &str,
    message_id: i64,
    limit: usize,
) -> Result<Vec<Value>> {
    in_one_read(db, |db| {
        let set = lineage_rows(db, &[sid.to_owned()], true)?;
        let Some(index) = set.rows.iter().position(|r| {
            id(r).is_some_and(|k| k == message_id || set.first_ids.get(&k) == Some(&message_id))
        }) else {
            return Ok(vec![]);
        };
        Ok(set
            .rows
            .into_iter()
            .skip(index + 1)
            .filter_map(|mut row| {
                let text = prompt_text(&row)?;
                row["content"] = text.into();
                Some(row)
            })
            .take(limit)
            .collect())
    })
}

crate::native::inputs::fields! {
    Message {
        content,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Part {
        text => "",
    }
}

crate::native::inputs::required! {
    Counts {
        offset,
        total,
    }
    Entry {
        row_id,
    }
    Msg {
        display_metadata,
    }
    Row {
        api_content,
        content,
        display_kind,
        display_metadata,
        id,
        row_id,
        timestamp,
    }
    Selected {
        sort_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Live {
        content,
    }
}

crate::native::inputs::assign! {
    Params {
        set_start ["start"],
    }
}
