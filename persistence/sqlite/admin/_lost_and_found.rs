//! Classify recovered cells without running a shell or executing recovered SQL.
use super::_schema_history::reachable_physical_layouts;
use crate::session_rules::session_ids::is_known_session_id;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn source(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() <= 32
            && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    })
}
fn role(v: &Value) -> bool {
    matches!(v.as_str(), Some("user" | "assistant" | "tool" | "system"))
}
fn nonempty(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty())
}
fn epoch(v: &Value) -> bool {
    v.as_f64().is_some_and(|n| (1e9..=4e9).contains(&n))
}

pub fn classify_lost_and_found_row(nfield: usize, cells: &[Value]) -> Option<&'static str> {
    if cells.len() >= 3 && cells[0].is_null() {
        return (nonempty(&cells[1]) && role(&cells[2])).then_some("messages");
    }
    if !is_known_session_id(cells.first()?.as_str()?) {
        return None;
    }
    if nfield == 18 {
        return nonempty(cells.get(1)?).then_some("session_model_usage");
    }
    if nfield >= 14
        && (source(cells.get(1)?)
            || (cells.len() > 3
                && source(&cells[3])
                && cells[1..3].iter().all(|v| v.is_null() || v.is_i64())))
    {
        return Some("sessions");
    }
    None
}

fn cell_fits(table: &str, column: &str, v: &Value) -> bool {
    if v.is_null() {
        return true;
    }
    match column {
        "id" if table == "sessions" => v.as_str().is_some_and(is_known_session_id),
        "source" => source(v),
        "started_at" | "timestamp" => epoch(v),
        "role" => role(v),
        "model" | "session_id" => nonempty(v),
        "active" | "compacted" | "pinned" | "archived" | "_compressed_summary" | "observed" => {
            v == 0 || v == 1
        }
        "system_prompt_hash" => v
            .as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
        "session_key" => v.as_str().is_some_and(|s| s.starts_with("agent:")),
        "model_config" | "origin_json" | "display_metadata" | "tool_calls"
        | "reasoning_details" | "api_content" => v
            .as_str()
            .is_some_and(|s| s.is_empty() || s.starts_with(['{', '['])),
        "cwd" | "git_repo_root" => v
            .as_str()
            .is_some_and(|s| s.starts_with(['/', '~']) || s.as_bytes().get(1) == Some(&b':')),
        "billing_base_url" => v.as_str().is_some_and(|s| s.contains("://")),
        k if k.ends_with("_count")
            || k.ends_with("_tokens")
            || k.ends_with("_generation")
            || k.ends_with("_revision") =>
        {
            v.is_i64()
        }
        k if k.ends_with("_at") || k.ends_with("_usd") || k.ends_with("_seen") => v.is_number(),
        _ => true,
    }
}

#[derive(Default)]
pub struct LayoutEvidence {
    widths: BTreeSet<usize>,
    by_position: Vec<Vec<Value>>,
}
impl LayoutEvidence {
    pub fn add(&mut self, cells: &[Value]) {
        self.widths.insert(cells.len());
        if self.by_position.len() < cells.len() {
            self.by_position.resize_with(cells.len(), Vec::new);
        }
        for (i, v) in cells.iter().enumerate() {
            let sample = &mut self.by_position[i];
            if !v.is_null() && sample.len() < 512 && !sample.contains(v) {
                sample.push(v.clone());
            }
        }
    }
}
/// Keep only columns with unanimous positional evidence. Abandon an ambiguous
/// search at the budget boundary, never treating a partial search as consensus.
pub fn infer_physical_layouts(
    table: &str,
    evidence: &LayoutEvidence,
) -> BTreeMap<usize, Vec<Option<String>>> {
    let mut result: BTreeMap<usize, Vec<Option<String>>> = BTreeMap::new();
    let mut seen = 0;
    if evidence.widths.is_empty() {
        return result;
    }
    let _ = reachable_physical_layouts(
        table,
        |layout, start| {
            layout.len() <= evidence.by_position.len()
                && layout.iter().enumerate().skip(start).all(|(i, c)| {
                    evidence.by_position[i]
                        .iter()
                        .all(|v| cell_fits(table, c, v))
                })
        },
        |layout| {
            seen += 1;
            if seen > 50_000 {
                return false;
            }
            if evidence.widths.contains(&layout.len()) {
                let columns = result
                    .entry(layout.len())
                    .or_insert_with(|| layout.iter().map(|c| Some(c.to_string())).collect());
                for (column, name) in columns.iter_mut().zip(layout) {
                    if column.as_deref() != Some(*name) {
                        *column = None;
                    }
                }
            }
            true
        },
    );
    if seen > 50_000 {
        result.clear();
    }
    result
}

pub fn map_lost_and_found_rows(rows: &[Vec<Value>]) -> Vec<(&'static str, Value)> {
    let mut by_table: BTreeMap<&'static str, LayoutEvidence> = BTreeMap::new();
    for row in rows {
        if let Some(table) = classify_lost_and_found_row(row.len(), row) {
            by_table.entry(table).or_default().add(row);
        }
    }
    let mut result = Vec::new();
    for (table, evidence) in by_table {
        let layouts = infer_physical_layouts(table, &evidence);
        for row in rows
            .iter()
            .filter(|r| classify_lost_and_found_row(r.len(), r) == Some(table))
        {
            let Some(layout) = layouts.get(&row.len()) else {
                continue;
            };
            let mut mapped = serde_json::Map::new();
            for (key, v) in layout.iter().zip(row) {
                if let Some(k) = key.as_ref().filter(|k| cell_fits(table, k, v)) {
                    mapped.insert(k.clone(), v.clone());
                }
            }
            result.push((table, Value::Object(mapped)));
        }
    }
    result
}

crate::native::failure::named! {
    LostAndFoundError: ["RuntimeError", "Exception"],
}

pub fn matches_handoff_states(value: &str) -> bool {
    matches!(value, "pending" | "running" | "completed" | "failed")
}

pub fn matches_known_sources(value: &str) -> bool {
    matches!(
        value,
        "cli"
            | "telegram"
            | "discord"
            | "slack"
            | "whatsapp"
            | "signal"
            | "matrix"
            | "irc"
            | "email"
            | "x"
            | "twitter"
            | "api"
            | "gateway"
            | "web"
            | "dashboard"
            | "tool"
            | "subagent"
            | "cron"
            | "recovered"
            | "imported"
            | "acp"
    )
}

pub fn matches_title_sources(value: &str) -> bool {
    matches!(value, "derived" | "llm" | "user")
}

crate::native::patterns::compiled!(SESSION_KEY_PATTERN, r#"^agent:[^:]+:"#);

crate::native::patterns::compiled!(TOKEN_PATTERN, r#"^[a-z][a-z0-9_.:-]*$"#);

pub const SQLITE_HEADER_LENGTH: usize = 100;
pub const SAMPLE_CAP: usize = 512;

crate::native::inputs::required! {
    Info {
        message_count,
        started_at,
    }
    Report {
        mapped,
        unrecognized_layout_widths,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Affinity {
        char ["CHAR"],
        clob ["CLOB"],
        doub ["DOUB"],
        floa ["FLOA"],
        int ["INT"],
        real ["REAL"],
        text ["TEXT"],
    }
    Declared {
        int ["INT"],
        real ["REAL"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Positions {
        handoff_error,
        handoff_state,
    }
}

crate::native::inputs::assign! {
    Report {
        set_direct_table_rows ["direct_table_rows"],
        set_inferred_layouts ["inferred_layouts"],
        set_lost_and_found_tables ["lost_and_found_tables"],
    }
    Result {
        set_usage_rows_retained ["usage_rows_retained"],
    }
}
