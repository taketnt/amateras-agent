//! Durable cooldown rollback and detection of unread concurrent rows.
use super::conversation_compression_archive::{
    array, count, projected, truthy, ABSORBED_ROW_IDS, MERGED_ROWS, OWN_ROW, RETIRED_ROWS,
    UNNAMED_ROWS,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const UNREAD_ROWS_BLOCK: &str = "unread_rows";
const COOLDOWN_STATE: [&str; 3] = [
    "_summary_failure_cooldown_until",
    "_last_summary_error",
    "_cooldown_persist_failed",
];

#[derive(Debug, Clone, PartialEq)]
pub struct CooldownSnapshot {
    pub session_exists: bool,
    pub cooldown_until: Option<f64>,
    pub error: Option<String>,
}
pub trait CooldownStore {
    fn read_snapshot(&self, sid: &str) -> Result<CooldownSnapshot, String>;
    fn restore(&self, sid: &str, snapshot: &CooldownSnapshot) -> Result<(), String>;
    fn record(&self, sid: &str, until: f64, error: Option<&str>) -> Result<(), String>;
    fn clear(&self, sid: &str) -> Result<(), String>;
}

#[derive(Default, Debug, PartialEq)]
pub struct Capture {
    pub authoritative: Option<bool>,
    pub durable: Option<CooldownSnapshot>,
}

/// Read the raw snapshot before refreshing the compressor. The caller holds the lease
/// throughout and supplies the refreshed fields only for an authoritative refresh.
pub fn capture_authoritative_cooldown_under_lease(
    store: Option<&dyn CooldownStore>,
    sid: &str,
    attempt: &mut Value,
    refresh: impl FnOnce() -> Result<(Option<bool>, Value), String>,
) -> Capture {
    let Some(store) = store.filter(|_| !sid.is_empty()) else {
        return Capture::default();
    };
    let failed = Capture {
        authoritative: Some(false),
        durable: None,
    };
    let Ok(raw) = store.read_snapshot(sid) else {
        return failed;
    };
    let Ok((authoritative, fields)) = refresh() else {
        return failed;
    };
    if authoritative != Some(true) {
        return Capture {
            authoritative,
            durable: None,
        };
    }
    if !attempt.is_object() || !fields.is_object() {
        return failed;
    }
    for key in COOLDOWN_STATE {
        if let Some(value) = fields.get(key) {
            attempt[key] = value.clone();
        }
    }
    Capture {
        authoritative,
        durable: Some(raw),
    }
}

/// Authoritative rollback is exact and propagates errors. A cached rollback
/// converts the remaining monotonic duration into a wall-clock deadline.
pub fn rollback_durable_cooldown(
    store: Option<&dyn CooldownStore>,
    sid: &str,
    attempt: &Value,
    capture: &Capture,
    monotonic: f64,
    wall_time: f64,
) -> Result<(), String> {
    let Some(store) = store.filter(|_| !sid.is_empty()) else {
        return Ok(());
    };
    if capture.authoritative == Some(true) {
        let snapshot = capture
            .durable
            .as_ref()
            .ok_or("exact compression cooldown rollback API is unavailable")?;
        return store.restore(sid, snapshot);
    }
    let until = &attempt[COOLDOWN_STATE[0]];
    let deadline = if !truthy(until) {
        0.
    } else if let Some(t) = until
        .as_f64()
        .or_else(|| until.as_str()?.trim().parse().ok())
    {
        t
    } else {
        return Ok(());
    };
    let remaining = deadline - monotonic;
    if remaining > 0. {
        let _ = store.record(
            sid,
            wall_time + remaining,
            attempt[COOLDOWN_STATE[1]].as_str(),
        );
    } else {
        let _ = store.clear(sid);
    }
    Ok(())
}

fn row_key(m: &Value) -> String {
    let mut payload = json!({"role":m["role"], "content":null});
    if truthy(&m["content"]) {
        payload["content"] = m["content"].clone();
    }
    if truthy(&m["tool_call_id"]) {
        payload["tool_call_id"] = m["tool_call_id"].clone();
    }
    let ids: Vec<_> = array(&m["tool_calls"])
        .iter()
        .filter(|v| v.is_object())
        .map(|v| &v["id"])
        .collect();
    if !ids.is_empty() {
        payload["tool_call_ids"] = json!(ids);
    }
    payload.to_string()
}

/// Match held rows by durable identity, then by the multiplicity of unnamed payloads.
pub fn name_held_rows(
    messages: &[Value],
    rows: &BTreeMap<i64, Value>,
    saved: i64,
) -> (BTreeSet<i64>, bool) {
    let by_uid: HashMap<_, _> = rows
        .iter()
        .filter_map(|(&id, row)| {
            let uid = row["message_uid"].as_str().filter(|s| !s.is_empty())?;
            Some((uid, id))
        })
        .collect();
    let mut held = BTreeSet::from([saved]);
    let mut certain = true;
    let mut loaded = false;
    let mut claims = HashMap::<String, usize>::new();
    for m in messages.iter().filter(|m| m.is_object() && !projected(m)) {
        let own = m["_row_id"]
            .as_i64()
            .filter(|id| rows.contains_key(id))
            .or_else(|| by_uid.get(m["message_uid"].as_str()?).copied());
        let anonymous = own.is_none() && !truthy(&m["_row_id"]) && !truthy(&m["message_uid"]);
        if let Some(id) = own {
            loaded |= id != saved;
            held.insert(id);
        }
        let mut folded: BTreeSet<_> = array(&m[ABSORBED_ROW_IDS])
            .iter()
            .filter_map(Value::as_i64)
            .filter(|id| rows.contains_key(id))
            .collect();
        folded.extend(
            array(&m["_absorbed_message_uids"])
                .iter()
                .filter_map(|uid| by_uid.get(uid.as_str()?).copied()),
        );
        held.extend(folded.iter().copied());
        let retired = array(&m[RETIRED_ROWS]).iter().filter(|r| r.is_object());
        let dropped = retired.clone().filter(|r| !truthy(&r[OWN_ROW]));
        let users = folded
            .iter()
            .filter(|id| rows[*id]["role"] == "user")
            .count();
        if count(&m[MERGED_ROWS]).saturating_sub(1) > users
            || count(&m[UNNAMED_ROWS]) > dropped.clone().count()
        {
            certain = false;
        }
        let mut named = HashMap::<String, usize>::new();
        for id in folded {
            *named.entry(row_key(&rows[&id])).or_default() += 1;
        }
        for row in dropped {
            let key = row_key(row);
            let remaining = named.entry(key.clone()).or_default();
            if *remaining > 0 {
                *remaining -= 1;
            } else {
                *claims.entry(key).or_default() += 1;
            }
        }
        if anonymous {
            let original = retired
                .into_iter()
                .find(|row| truthy(&row[OWN_ROW]))
                .unwrap_or(m);
            *claims.entry(row_key(original)).or_default() += 1;
        }
    }
    if !loaded {
        return (rows.keys().copied().collect(), true);
    }
    let mut alike = HashMap::<String, Vec<i64>>::new();
    for (&id, row) in rows {
        alike.entry(row_key(row)).or_default().push(id);
    }
    for (key, count) in claims {
        let Some(matches) = alike.get(&key) else {
            certain = false;
            continue;
        };
        let others: Vec<_> = matches
            .iter()
            .copied()
            .filter(|id| !held.contains(id))
            .collect();
        if others.len() > count {
            certain = false;
        } else {
            held.extend(others);
        }
    }
    (held, certain)
}

pub trait ConversationReader {
    fn active_watermark(&self, sid: &str) -> Result<Option<i64>, String>;
    fn read_conversation(&self, sid: &str, include_row_ids: bool) -> Result<Vec<Value>, String>;
}
pub fn active_watermark(reader: &dyn ConversationReader, sid: &str) -> Result<i64, String> {
    Ok(reader.active_watermark(sid)?.unwrap_or_default())
}
pub fn read_conversation(
    reader: &dyn ConversationReader,
    sid: &str,
    include_row_ids: bool,
) -> Result<Vec<Value>, String> {
    reader.read_conversation(sid, include_row_ids)
}

#[derive(Default, Debug, PartialEq)]
pub struct CompactionState {
    pub covered_ids: Option<Vec<i64>>,
    pub compaction_put_off: bool,
    pub compression_blocked_transient: Option<&'static str>,
}
impl CompactionState {
    /// Evaluate one attempt under its own lease. Never copy the previous
    /// session's coverage into a fresh attempt.
    pub fn cover_unseen_rows_under_lease(
        &mut self,
        reader: Option<&dyn ConversationReader>,
        lease: &mut super::conversation_compression_lease::CompressionLease,
        saved: Option<(&str, i64)>,
        messages: &[Value],
    ) -> bool {
        self.covered_ids = None;
        if !self.cover_unseen_rows(reader, lease.session_id(), saved, messages) {
            return false;
        }
        if let Some(covered) = self.covered_ids.as_ref() {
            lease.covered_ids = Some(covered.clone());
        }
        true
    }

    pub fn put_compaction_off(&mut self) -> bool {
        self.compaction_put_off = true;
        self.compression_blocked_transient = Some(UNREAD_ROWS_BLOCK);
        false
    }

    pub fn cover_unseen_rows(
        &mut self,
        reader: Option<&dyn ConversationReader>,
        sid: &str,
        saved: Option<(&str, i64)>,
        messages: &[Value],
    ) -> bool {
        let (Some(reader), Some((saved_sid, saved))) = (reader, saved) else {
            return true;
        };
        if sid != saved_sid {
            return true;
        }
        let Ok(rows) = read_conversation(reader, sid, true) else {
            return self.put_compaction_off();
        };
        let known: BTreeMap<_, _> = rows
            .into_iter()
            .filter_map(|row| {
                let id = row["_row_id"].as_i64()?;
                (id <= saved).then_some((id, row))
            })
            .collect();
        if !known.contains_key(&saved) {
            return true;
        }
        let (held, certain) = name_held_rows(messages, &known, saved);
        if known
            .range(..saved)
            .next_back()
            .is_none_or(|(id, _)| held.contains(id))
        {
            return true;
        }
        if !certain {
            return self.put_compaction_off();
        }
        self.covered_ids = Some(held.into_iter().collect());
        true
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        message_uid,
    }
    Snapshot {
        last_summary_error ["_last_summary_error"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Values {
        persistence ["_persistence"],
        session_db ["_session_db"],
    }
}

crate::native::inputs::required! {
    DurableState {
        cooldown_until,
        error,
        session_exists,
    }
    Payload {
        content,
    }
    Row {
        message_uid,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Values {
        session_id ["_session_id"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Rows;
    impl ConversationReader for Rows {
        fn active_watermark(&self, _: &str) -> Result<Option<i64>, String> {
            Ok(None)
        }
        fn read_conversation(&self, sid: &str, ids: bool) -> Result<Vec<Value>, String> {
            assert!(ids);
            if sid == "blocked" {
                return Err("busy".into());
            }
            Ok((1..=5).map(|id|json!({"_row_id":id,"role":"user","message_uid":id.to_string(),"content":"same"})).collect())
        }
    }
    #[test]
    fn excludes_concurrent_rows_and_defers_if_ambiguous() {
        let mut state = CompactionState::default();
        let messages = [
            json!({"message_uid":"1"}),
            json!({"role":"user","content":"same"}),
        ];
        assert!(state.cover_unseen_rows(Some(&Rows), "s", Some(("s", 4)), &messages[..1]));
        assert_eq!(state.covered_ids, Some(vec![1, 4]));
        assert!(!state.cover_unseen_rows(Some(&Rows), "s", Some(("s", 4)), &messages));
        assert_eq!(state.compression_blocked_transient, Some(UNREAD_ROWS_BLOCK));
        assert!(!state.cover_unseen_rows(Some(&Rows), "blocked", Some(("blocked", 4)), &[]));
    }
    #[test]
    fn merged_row_can_name_both_ids_and_uids() {
        let mut state = CompactionState::default();
        let m = json!({"_row_id":1,"_absorbed_message_uids":["2","2"],"_merged_durable_rows":2});
        assert!(state.cover_unseen_rows(Some(&Rows), "s", Some(("s", 4)), &[m]));
        assert_eq!(state.covered_ids, Some(vec![1, 2, 4]));
    }

    struct Clock;
    impl CooldownStore for Clock {
        fn read_snapshot(&self, _: &str) -> Result<CooldownSnapshot, String> {
            Ok(CooldownSnapshot {
                session_exists: false,
                cooldown_until: None,
                error: None,
            })
        }
        fn restore(&self, _: &str, snapshot: &CooldownSnapshot) -> Result<(), String> {
            assert!(!snapshot.session_exists);
            Err("exact restore failed".into())
        }
        fn record(&self, _: &str, until: f64, _: Option<&str>) -> Result<(), String> {
            assert_eq!(until, 1010.);
            Err("best effort".into())
        }
        fn clear(&self, _: &str) -> Result<(), String> {
            panic!()
        }
    }
    #[test]
    fn exact_errors_propagate_but_legacy_deadlines_are_best_effort() {
        let mut state = json!({"client":"preserve"});
        let captured =
            capture_authoritative_cooldown_under_lease(Some(&Clock), "s", &mut state, || {
                Ok((
                    Some(true),
                    json!({"_summary_failure_cooldown_until":20,"client":"ignore"}),
                ))
            });
        assert_eq!(state["client"], "preserve");
        assert!(
            rollback_durable_cooldown(Some(&Clock), "s", &state, &captured, 10., 1000.).is_err()
        );
        assert!(rollback_durable_cooldown(
            Some(&Clock),
            "s",
            &state,
            &Capture::default(),
            10.,
            1000.
        )
        .is_ok());
    }
    #[test]
    fn unread_rows_are_excluded_from_the_actual_lease() {
        use super::super::conversation_compression_lease::{CompressionLease, Lifecycle};
        use std::sync::Arc;
        struct Session;
        impl Lifecycle for Session {
            fn status_emitted(&self) -> bool {
                false
            }
            fn complete(&self) {}
            fn clear_holder_if_current(&self, _: &str) {}
        }
        let mut lease = CompressionLease::acquire(None, "s", "", 0., None, None, Arc::new(Session))
            .unwrap()
            .unwrap();
        let mut state = CompactionState::default();
        let messages = [json!({"_row_id":1})];
        assert!(state.cover_unseen_rows_under_lease(
            Some(&Rows),
            &mut lease,
            Some(("s", 4)),
            &messages,
        ));
        assert_eq!(lease.covered_ids, Some(vec![1, 4]));
        lease.covered_ids = None;
        assert!(state.cover_unseen_rows_under_lease(
            Some(&Rows),
            &mut lease,
            Some(("other", 4)),
            &messages,
        ));
        assert_eq!(lease.covered_ids, None);
    }
}
