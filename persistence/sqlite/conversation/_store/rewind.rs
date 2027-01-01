use super::{
    mutation_transcript::rewind_with_handoff,
    sql_common::in_one_read,
    uid_projection::{active, id, stored_rows},
};
use crate::session_rules::turns::{split_user_originated_turn, typed_prompt_content};
use rusqlite::{Connection, Error::InvalidQuery, Result, TransactionBehavior};
use serde_json::Value;

#[derive(Debug)]
pub struct RewindPlan {
    sid: String,
    revision: i64,
    expected_ids: Vec<i64>,
    target: i64,
    stored: Value,
    handoff: Option<Value>,
    live: Value,
    turns: usize,
}
impl RewindPlan {
    pub fn target(&self) -> i64 {
        self.target
    }
    pub fn content(&self) -> &Value {
        &self.live["content"]
    }
    pub fn turns_undone(&self) -> usize {
        self.turns
    }
}
pub struct RewindOutcome {
    pub live_view: Value,
    pub rewound_count: usize,
    pub turns_undone: usize,
}

pub fn plan_user_turn_rewind(
    db: &Connection,
    sid: &str,
    ordinal: isize,
    require_retryable: bool,
) -> Result<RewindPlan> {
    in_one_read(db, |db| {
        let revision = db.query_row(
            "SELECT revision FROM sessions WHERE id=?1 AND archived=0",
            [sid],
            |r| r.get(0),
        )?;
        let rows = stored_rows(db, sid)?;
        let expected_ids = rows.iter().filter(|r| active(r)).filter_map(id).collect();
        let turns = rows
            .iter()
            .filter(|r| active(r))
            .filter_map(|row| {
                let (handoff, live) = split_user_originated_turn(row);
                Some((row, handoff, live?))
            })
            .collect::<Vec<_>>();
        let index = if ordinal < 0 {
            turns
                .len()
                .checked_sub(ordinal.unsigned_abs())
                .ok_or(InvalidQuery)?
        } else {
            ordinal as usize
        };
        let (row, handoff, view) = turns.get(index).ok_or(InvalidQuery)?;
        let mut live = view.clone();
        live["content"] = typed_prompt_content(&view["content"], row);
        if row.get("_merged_turn_prefix").is_some() || row.get("_merged_turn_spans").is_some() {
            return Err(InvalidQuery);
        }
        if require_retryable && live["content"].as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err(InvalidQuery);
        }
        Ok(RewindPlan {
            sid: sid.into(),
            revision,
            expected_ids,
            target: id(row).ok_or(InvalidQuery)?,
            stored: row["content"].clone(),
            handoff: handoff.clone(),
            live,
            turns: turns.len() - index,
        })
    })
}
pub fn rewind_user_turn(db: &mut Connection, plan: RewindPlan) -> Result<RewindOutcome> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (ids, _) = rewind_with_handoff(
        &tx,
        &plan.sid,
        plan.target,
        &plan.expected_ids,
        &plan.stored,
        plan.revision,
        plan.handoff.as_ref(),
    )?;
    tx.commit()?;
    Ok(RewindOutcome {
        live_view: plan.live,
        rewound_count: ids.len(),
        turns_undone: plan.turns,
    })
}

crate::native::failure::named! {
    RewindTargetUnavailableError: ["ValueError", "Exception"],
}

crate::native::inputs::fields! {
    Message {
        content,
        role || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        replacement_message_id,
        replacement_message_uid,
        rewound_count => 0,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    DurableMessage {
        display_kind,
        role,
        row_id ["_row_id"],
    }
    LiveView {
        content,
    }
    StoredView {
        content,
    }
    Target {
        row_id ["_row_id"],
    }
}

crate::native::inputs::required! {
    Row {
        active,
        content,
        display_metadata,
        role,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Warm {
        display_kind,
        role,
    }
}

crate::native::inputs::assign! {
    Warm {
        set_row_id ["_row_id"],
    }
}

crate::native::inputs::checks! {
    DurableMessage {
        has_display_kind ["display_kind"] truthy,
    }
    Warm {
        has_display_kind ["display_kind"] truthy,
    }
}
