//! Names and proof of coverage for a single transcript compaction.
use serde_json::Value;
use std::collections::HashSet;

pub const ABSORBED_ROW_IDS: &str = "_absorbed_row_ids";
pub const PERSISTED: &str = "_db_persisted";
pub const RETIRED_ROWS: &str = "_retired_durable_rows";
pub const UNNAMED_ROWS: &str = "_unnamed_durable_rows";
pub const MERGED_ROWS: &str = "_merged_durable_rows";
pub const OWN_ROW: &str = "_own_row";
pub const RETIRED_ROW: &str = "_retired_row";

pub(super) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}
pub(super) fn positive_id(value: &Value) -> Option<i64> {
    value.as_i64().filter(|&n| n > 0)
}
pub(super) fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
pub(super) fn projected(m: &Value) -> bool {
    truthy(&m["_projected_orphan"])
}
pub(super) fn count(v: &Value) -> usize {
    v.as_u64()
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or_default() as usize
}

#[derive(Debug, PartialEq, Clone)]
pub struct HeldMessage {
    pub role: String,
    pub content: Value,
    pub tool_call_id: Option<String>,
    pub tool_calls: Vec<Value>,
    pub timestamp: Option<serde_json::Number>,
    pub row_id: Option<i64>,
    pub persisted: bool,
    pub db_row_snapshot: Option<String>,
    pub message_uid: Option<String>,
    pub absorbed_row_ids: Vec<i64>,
    pub merged_durable_rows: u64,
    pub retired_durable_rows: Vec<HeldMessage>,
    pub tool_call_ids: Vec<Value>,
    pub own_row: bool,
    pub retired_row: bool,
}

pub fn held_message(m: &Value) -> HeldMessage {
    let tool_calls = match &m["tool_calls"] {
        Value::String(s) => serde_json::from_str::<Vec<Value>>(s).unwrap_or_default(),
        data => array(data).to_vec(),
    };
    HeldMessage {
        role: m["role"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("unknown")
            .into(),
        content: m["content"].clone(),
        tool_call_id: m["tool_call_id"].as_str().map(str::to_owned),
        tool_calls,
        timestamp: match &m["timestamp"] {
            Value::Number(n) => Some(n.clone()),
            _ => None,
        },
        row_id: positive_id(&m["_row_id"]),
        persisted: truthy(&m[PERSISTED]),
        db_row_snapshot: m["_db_row_snapshot"].as_str().map(str::to_owned),
        message_uid: m["message_uid"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        absorbed_row_ids: array(&m[ABSORBED_ROW_IDS])
            .iter()
            .filter_map(positive_id)
            .collect(),
        merged_durable_rows: m[MERGED_ROWS].as_u64().unwrap_or_default(),
        retired_durable_rows: array(&m[RETIRED_ROWS])
            .iter()
            .filter(|v| v.is_object())
            .map(held_message)
            .collect(),
        tool_call_ids: array(&m["tool_call_ids"]).to_vec(),
        own_row: truthy(&m[OWN_ROW]),
        retired_row: truthy(&m[RETIRED_ROW]),
    }
}

#[derive(Default, Debug, PartialEq, Clone)]
pub struct Coverage {
    pub covered_ids: Vec<i64>,
    pub unresolved: Vec<Value>,
}

pub fn held_archive_coverage(messages: &[Value], tail: &[Value]) -> Coverage {
    let mut result = Coverage::default();
    let mut seen = HashSet::new();
    for m in messages
        .iter()
        .chain(tail)
        .filter(|m| m.is_object() && !projected(m))
    {
        let id = positive_id(&m["_row_id"]);
        if id.is_none() {
            result.unresolved.push(m.clone());
        }
        for id in id
            .into_iter()
            .chain(array(&m[ABSORBED_ROW_IDS]).iter().filter_map(positive_id))
        {
            if seen.insert(id) {
                result.covered_ids.push(id);
            }
        }
    }
    result
}

pub fn newest_exact_held_id(messages: &[Value], tail: &[Value]) -> Option<i64> {
    messages
        .iter()
        .filter(|m| truthy(&m[PERSISTED]))
        .chain(tail)
        .filter_map(|m| positive_id(&m["_row_id"]))
        .max()
}

/// None selects the watermark path. The caller supplies a session-scoped active-row lookup.
pub fn coverage_for_commit(
    messages: &[Value],
    tail: &[Value],
    mut active: impl FnMut(i64) -> Result<bool, String>,
) -> Result<Option<Coverage>, String> {
    if let Some(id) = newest_exact_held_id(messages, tail) {
        if !active(id)? {
            return Ok(None);
        }
    }
    let mut coverage = held_archive_coverage(messages, tail);
    let mut retired = Vec::new();
    for m in &coverage.unresolved {
        let rows = array(&m[RETIRED_ROWS]).iter().filter(|r| r.is_object());
        if count(&m[UNNAMED_ROWS]) > rows.clone().filter(|r| !truthy(&r[OWN_ROW])).count() {
            return Ok(None);
        }
        for mut row in rows.cloned() {
            row[PERSISTED] = true.into();
            row[RETIRED_ROW] = true.into();
            retired.push(row);
        }
    }
    coverage.unresolved.extend(retired);
    Ok((!coverage.covered_ids.is_empty()
        || coverage.unresolved.iter().any(|m| truthy(&m[PERSISTED])))
    .then_some(coverage))
}

#[derive(Default)]
pub struct CommitOptions {
    /// None disables the watermark; zero means the active set was empty.
    pub watermark: Option<i64>,
    pub tail_count: usize,
    pub lock_holder: Option<String>,
    pub model_config_patch: Option<Value>,
    pub carried_messages: Vec<Value>,
    pub held_for_cas: Option<Vec<Value>>,
    pub coverage: Option<Coverage>,
    pub system_prompt: Option<String>,
}

impl CommitOptions {
    /// Resolve durable coverage and the archive cap against the same session as
    /// the lease. A coverage proof from the unread-row check takes precedence.
    pub fn bind_lease(
        &mut self,
        lease: &super::conversation_compression_lease::CompressionLease,
        history: &dyn super::conversation_compression_watermark::History,
        original: &[Value],
        messages: &[Value],
        verbatim_tail: &[Value],
        stale_raises: bool,
    ) -> Result<(), super::conversation_compression_watermark::WatermarkError> {
        use super::conversation_compression_watermark::{held_archive_watermark, WatermarkError};
        let sid = lease.session_id();
        let coverage = match lease.covered_ids.as_ref().filter(|ids| !ids.is_empty()) {
            Some(ids) => Some(Coverage {
                covered_ids: ids.clone(),
                unresolved: Vec::new(),
            }),
            None => coverage_for_commit(original, verbatim_tail, |id| {
                history.message_role(sid, id).map(|role| role.is_some())
            })
            .map_err(WatermarkError::Persistence)?,
        };
        let watermark = held_archive_watermark(
            history,
            sid,
            lease.watermark,
            messages,
            verbatim_tail,
            stale_raises,
        )?;
        self.lock_holder = lease.holder().map(str::to_owned);
        self.coverage = coverage;
        self.watermark = watermark;
        Ok(())
    }
}

pub struct Compaction {
    pub session_id: String,
    pub replacements: Vec<Value>,
    pub options: CommitOptions,
    pub carried: Vec<HeldMessage>,
    pub held_for_cas: Option<Vec<HeldMessage>>,
    pub unresolved: Vec<HeldMessage>,
}

/// Row stamps are returned in replacement order. A legacy writer can return
/// None when it has already applied its own annotations to the replacement rows.
pub trait ArchiveWriter {
    fn compact(&mut self, request: &mut Compaction) -> Result<Option<Vec<RowStamp>>, String>;
}

#[derive(Default, Debug)]
pub struct RowStamp {
    pub id: i64,
    pub message_uid: Option<String>,
    pub timestamp: Value,
    pub db_row_snapshot: Option<String>,
    pub tool_call_uids: Option<Value>,
    pub tool_call_uid: Option<String>,
}

/// Annotation failures happen after a successful commit and must not cause a retry.
#[derive(Debug, PartialEq)]
pub enum CommitStatus {
    Committed,
    AnnotationFailed,
}

pub fn commit_compaction(
    writer: &mut dyn ArchiveWriter,
    session_id: &str,
    live: &mut [Value],
    mut options: CommitOptions,
) -> Result<CommitStatus, String> {
    let start = live.len().saturating_sub(options.tail_count);
    options.tail_count -= live[start..].iter().filter(|m| projected(m)).count();
    options.carried_messages.retain(|m| !projected(m));
    if let Some(rows) = &mut options.held_for_cas {
        rows.retain(|m| !projected(m));
    }
    let held = |rows: &[Value]| {
        rows.iter()
            .filter(|m| m.is_object())
            .map(held_message)
            .collect::<Vec<_>>()
    };
    let indices: Vec<_> = (0..live.len()).filter(|&i| !projected(&live[i])).collect();
    let mut request = Compaction {
        session_id: session_id.into(),
        replacements: indices.iter().map(|&i| live[i].clone()).collect(),
        carried: held(&options.carried_messages),
        held_for_cas: options.held_for_cas.as_deref().map(held),
        unresolved: options
            .coverage
            .as_ref()
            .map(|c| held(&c.unresolved))
            .unwrap_or_default(),
        options,
    };
    let Some(stamps) = writer.compact(&mut request)? else {
        for (index, row) in indices.into_iter().zip(request.replacements) {
            live[index] = row;
        }
        return Ok(CommitStatus::Committed);
    };
    let mut failed = stamps.len() != indices.len();
    for &i in &indices {
        if let Some(obj) = live[i].as_object_mut() {
            obj.remove("_canonical_row");
        } else {
            failed = true;
        }
    }
    for (index, stamp) in indices.into_iter().zip(stamps) {
        let row = &mut live[index];
        if !row.is_object() || stamp.id <= 0 {
            failed = true;
            continue;
        }
        row["_row_id"] = stamp.id.into();
        if let Some(uid) = stamp.message_uid.filter(|s| !s.is_empty()) {
            row["message_uid"] = uid.into();
        }
        if let Some(snapshot) = stamp.db_row_snapshot {
            row["_db_row_snapshot"] = snapshot.into();
            row["timestamp"] = stamp.timestamp;
            if let Some(ids) = stamp.tool_call_uids {
                row["_tool_call_uids"] = ids;
            }
            if let Some(id) = stamp.tool_call_uid {
                row["_tool_call_uid"] = id.into();
            }
        }
    }
    Ok(if failed {
        CommitStatus::AnnotationFailed
    } else {
        CommitStatus::Committed
    })
}

crate::native::inputs::fields! {
    Kwargs {
        covered_ids,
        lock_holder,
        model_config_patch,
        tail_count => 0,
        watermark,
    }
    Message {
        content,
        db_row_snapshot ["_db_row_snapshot"],
        message_uid,
        projected_orphan ["_projected_orphan"],
        role,
        row_id ["_row_id"],
        timestamp,
        tool_call_id,
        tool_call_ids,
        tool_calls,
    }
}

crate::native::inputs::edits! {
    Kwargs {
        pop_system_prompt remove ["system_prompt"] => null,
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_tail_count ["tail_count"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coverage_names_absorbed_and_retired_rows_without_duplicates() {
        let live = [
            json!({"_row_id":2,"_absorbed_row_ids":[true,-1,3,2],"_db_persisted":true}),
            json!({"_unnamed_durable_rows":1,"_retired_durable_rows":[{"role":"tool"}]}),
        ];
        let result = coverage_for_commit(&live, &[json!({"_row_id":3})], |id| Ok(id == 3))
            .unwrap()
            .unwrap();
        assert_eq!(result.covered_ids, [2, 3]);
        let m = held_message(&result.unresolved[1]);
        assert!(m.retired_row && m.persisted);
        assert!(coverage_for_commit(&live, &[], |_| Ok(false))
            .unwrap()
            .is_none());
        assert!(coverage_for_commit(
            &[json!({"_unnamed_durable_rows":1,"_db_persisted":true})],
            &[],
            |_| Ok(true)
        )
        .unwrap()
        .is_none());
    }

    struct Writer;
    impl ArchiveWriter for Writer {
        fn compact(&mut self, request: &mut Compaction) -> Result<Option<Vec<RowStamp>>, String> {
            assert_eq!(request.options.tail_count, 1);
            assert_eq!(request.replacements.len(), 1);
            assert!(request.held_for_cas.as_ref().unwrap().is_empty());
            Ok(Some(vec![RowStamp {
                id: 8,
                ..Default::default()
            }]))
        }
    }
    #[test]
    fn projected_notices_are_neither_stored_nor_stamped() {
        let notice = json!({"_projected_orphan":true});
        let mut live = [json!({"_canonical_row":1}), notice.clone()];
        let opts = CommitOptions {
            tail_count: 2,
            held_for_cas: Some(vec![notice.clone()]),
            ..Default::default()
        };
        assert_eq!(
            commit_compaction(&mut Writer, "s", &mut live, opts).unwrap(),
            CommitStatus::Committed
        );
        assert_eq!(live[0]["_row_id"], 8);
        assert!(live[0].get("_canonical_row").is_none());
        assert_eq!(live[1], notice);
    }
    #[test]
    fn failed_write_and_post_commit_annotation_failure_have_distinct_outcomes() {
        struct Db(bool);
        impl ArchiveWriter for Db {
            fn compact(
                &mut self,
                request: &mut Compaction,
            ) -> Result<Option<Vec<RowStamp>>, String> {
                assert_eq!(request.options.watermark, Some(0));
                assert_eq!(request.options.system_prompt.as_deref(), Some(""));
                if self.0 {
                    Ok(Some(vec![]))
                } else {
                    Err("rolled back".into())
                }
            }
        }
        let options = || CommitOptions {
            watermark: Some(0),
            system_prompt: Some(String::new()),
            ..Default::default()
        };
        let mut live = [json!({"_canonical_row":true})];
        assert!(commit_compaction(&mut Db(false), "s", &mut live, options()).is_err());
        assert!(live[0]["_canonical_row"] == true);
        assert_eq!(
            commit_compaction(&mut Db(true), "s", &mut live, options()).unwrap(),
            CommitStatus::AnnotationFailed
        );
        assert!(live[0].get("_canonical_row").is_none());
    }
}
