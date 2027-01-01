//! Session tombstone checks and compact terminal receipts.
use super::terminal::{encode_result, load_result, RESULT_PREFIX};
use crate::persistence::{core::canonical::canonical_dumps, sqlite::housekeeping::state_meta::get};
use rusqlite::Connection;
use serde_json::json;

pub const RETIRED_PREFIX: &str = "gateway.retired_session.v1.";
pub const VIEWER_CLOSE_PREFIX: &str = "gateway.viewer_close.v1:";
pub fn retired_in(db: &Connection, session: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM state_meta WHERE key=?)",
        [format!("{RETIRED_PREFIX}{session}")],
        |r| r.get(0),
    )
}
pub fn create_conflict(
    db: &Connection,
    session: &str,
) -> rusqlite::Result<Option<(&'static str, &'static str)>> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?)",
        [session],
        |r| r.get(0),
    )?;
    Ok(if exists {
        Some(("session_exists", "Session already exists"))
    } else if retired_in(db, session)? {
        Some((
            "session_deleted",
            "Session was deleted; its id cannot be reused",
        ))
    } else {
        None
    })
}
pub(crate) fn compact_result(db: &Connection, id: &str) -> rusqlite::Result<usize> {
    let key = format!("{RESULT_PREFIX}{id}");
    let Some(raw) = get(db, &key)? else {
        return Ok(0);
    };
    let Ok(mut doc) = load_result(&raw) else {
        return Ok(0);
    };
    if !doc.is_object() {
        return Ok(0);
    }
    if let Some(result) = doc["result"].as_object_mut() {
        for field in ["last_reasoning", "tools", "_turn_user_row"] {
            result.remove(field);
        }
        result.insert("messages".into(), json!([]));
    }
    let updated = canonical_dumps(&encode_result(doc));
    db.execute("UPDATE state_meta SET value=? WHERE key=?", [updated, key])?;
    Ok(raw.chars().count())
}

pub const ORDERED_MUTATION_TRANSCRIPT_FIELDS: &[&str] = &["target_message", "summary", "title"];

pub fn prefix_derived_local_prefixes(value: &str) -> bool {
    ["bot-chat:", "a2a:"]
        .iter()
        .any(|part| value.starts_with(part))
}

pub const ORDERED_RECEIPT_SESSION_PATHS: &[&str] = &[
    "$.result.session_id",
    "$.result.target_message.session_id",
    "$.result.target_session_id",
    "$.result.previous_target_session_id",
];

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        session_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        entry,
        lineage,
        request_id || "",
        result,
    }
    Value {
        result,
    }
}

crate::native::inputs::required! {
    Receipt {
        payload_digest,
    }
    Row {
        admission_id,
        execution_id,
        payload_json,
        principal_id,
        request_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    States {
        unknown ["unknown"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Receipt {
        session_id,
    }
    Value {
        session_id,
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_result ["result"],
        set_result_json ["result_json"] => null,
    }
    Row {
        set_lineage_json ["lineage_json"],
        set_payload_json ["payload_json"],
        set_receipts ["receipts"],
        set_retired_at ["retired_at"],
    }
    Value {
        set_result ["result"],
    }
}
