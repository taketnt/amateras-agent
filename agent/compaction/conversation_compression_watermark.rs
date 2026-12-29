//! Cap the archive boundary at the newest exact row held by the caller.
use super::conversation_compression_archive::{
    held_message, positive_id, truthy, HeldMessage, PERSISTED,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, PartialEq)]
pub enum WatermarkError {
    StaleHeldHistory(String),
    Persistence(String),
}
impl std::fmt::Display for WatermarkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StaleHeldHistory(msg) | Self::Persistence(msg) => f.write_str(msg),
        }
    }
}
impl std::error::Error for WatermarkError {}

pub trait History {
    fn message_role(&self, session_id: &str, id: i64) -> Result<Option<String>, String>;
    fn rewritten_held_row_ids(
        &self,
        session_id: &str,
        rows: &[HeldMessage],
    ) -> Result<Vec<i64>, String>;
    fn active_message_ids(&self, session_id: &str) -> Result<HashSet<i64>, String>;
    /// Stored rows with id, role, content, message_uid and compressed_summary.
    fn read_transcript(&self, session_id: &str) -> Result<Vec<Value>, String>;
}

pub fn held_archive_watermark(
    history: &dyn History,
    sid: &str,
    watermark: Option<i64>,
    messages: &[Value],
    tail: &[Value],
    stale_raises: bool,
) -> Result<Option<i64>, WatermarkError> {
    use WatermarkError::{Persistence, StaleHeldHistory};
    let Some(mark) = watermark else {
        return Ok(None);
    };
    let mut newest: Option<i64> = None;
    let mut last = None;
    let mut exact = Vec::new();
    for (rows, copied) in [(messages, false), (tail, true)] {
        for m in rows.iter().filter(|m| m.is_object()) {
            last = positive_id(&m["_row_id"]).filter(|_| copied || truthy(&m[PERSISTED]));
            newest = newest.max(last);
            if !copied && stale_raises && last.is_some() {
                exact.push(held_message(m));
            }
        }
    }
    if stale_raises && newest.is_some() {
        if let Some(id) = history
            .rewritten_held_row_ids(sid, &exact)
            .map_err(Persistence)?
            .into_iter()
            .min()
        {
            return Err(StaleHeldHistory(format!(
                "held row {id} of session {sid} was rewritten in place"
            )));
        }
    }
    let Some(id) = newest.filter(|_| last.is_some()) else {
        return Ok(watermark);
    };
    if id >= mark && !stale_raises {
        return Ok(watermark);
    }
    if history
        .message_role(sid, id)
        .map_err(Persistence)?
        .is_none()
    {
        if stale_raises {
            return Err(StaleHeldHistory(format!(
                "held row {id} of session {sid} is no longer active"
            )));
        }
        return Ok(watermark);
    }
    Ok(Some(id.min(mark)))
}

pub fn held_watermark(
    history: &dyn History,
    session_id: &str,
    watermark: Option<i64>,
    messages: &[Value],
    tail: &[Value],
) -> Result<Option<i64>, WatermarkError> {
    held_archive_watermark(history, session_id, watermark, messages, tail, false)
}

fn fence(s: &str, closing: bool) -> Option<usize> {
    let text = s
        .strip_prefix(if closing { "</" } else { "<" })?
        .trim_start();
    let rest = text
        .strip_prefix("memory-context")?
        .trim_start()
        .strip_prefix('>')?;
    Some(s.len() - rest.len())
}

fn note(s: &str) -> Option<usize> {
    let data = s
        .strip_prefix("[system note:")?
        .trim_start()
        .strip_prefix("the following is recalled memory context,")?
        .trim_start()
        .strip_prefix("not new user input.")?
        .trim_start()
        .strip_prefix("treat as ")?;
    let (kind, rest) = data.split_once(']')?;
    if kind == "informational background data."
        || (kind.starts_with("authoritative reference data") && kind.ends_with('.'))
    {
        Some(s.len() - rest.trim_start().len())
    } else {
        None
    }
}

/// Apply the same three passes as the loaded user and assistant message view.
fn loaded_view_content(role: &Value, content: &Value) -> Value {
    if !matches!(role.as_str(), Some("user" | "assistant")) {
        return content.clone();
    }
    let Some(raw) = content.as_str() else {
        return content.clone();
    };
    let mut text = raw.to_owned();
    for pass in 0..3 {
        let lower = text.to_ascii_lowercase();
        let mut out = String::new();
        let mut copied = 0;
        for (i, _) in lower.match_indices(if pass == 1 { '[' } else { '<' }) {
            if i < copied {
                continue;
            }
            let rest = &lower[i..];
            let size = match pass {
                0 => fence(rest, false).and_then(|start| {
                    rest[start..].match_indices("</").find_map(|(offset, _)| {
                        fence(&rest[start + offset..], true).map(|len| start + offset + len)
                    })
                }),
                1 => note(rest),
                _ => fence(rest, false).or_else(|| fence(rest, true)),
            };
            if let Some(size) = size {
                out.push_str(&text[copied..i]);
                copied = i + size;
            }
        }
        out.push_str(&text[copied..]);
        text = out;
    }
    text.trim().into()
}

/// A failed persistence read defers compression rather than risking loss of a concurrent edit.
pub fn held_history_predates_commit(
    history: Option<&dyn History>,
    sid: &str,
    messages: &[Value],
    tail: &[Value],
) -> bool {
    held_history_predates_commit_with_warning(history, sid, messages, tail, |message| {
        eprintln!("{message}");
    })
}

/// An unreadable archive check is a transient reason to skip this attempt.
/// The warning intentionally omits transcript contents and database errors.
pub fn held_history_predates_commit_with_warning(
    history: Option<&dyn History>,
    sid: &str,
    messages: &[Value],
    tail: &[Value],
    mut warn: impl FnMut(&str),
) -> bool {
    let Some(history) = history else { return false };
    let mut unreadable = || {
        warn(&format!(
            "held-history check for session {sid} failed (PersistenceError); skipping this compression cycle"
        ));
        true
    };
    let rows = messages.iter().chain(tail).filter(|m| m.is_object());
    let named: HashSet<_> = rows.clone().filter_map(|m| m["_row_id"].as_i64()).collect();
    let persisted = rows.clone().filter(|m| truthy(&m[PERSISTED]));
    let exact: HashSet<_> = persisted
        .clone()
        .filter_map(|m| m["_row_id"].as_i64())
        .collect();
    let uids: HashSet<_> = persisted
        .filter_map(|m| m["message_uid"].as_str())
        .filter(|s| !s.is_empty())
        .collect();
    if exact.is_empty() && uids.is_empty() {
        return false;
    }
    let held: HashMap<_, _> = rows
        .filter_map(|m| {
            let uid = m["message_uid"].as_str()?;
            uids.contains(uid).then_some((uid, &m["content"]))
        })
        .collect();
    let archived = if exact.is_empty() {
        false
    } else {
        let Ok(active) = history.active_message_ids(sid) else {
            return unreadable();
        };
        !exact.is_subset(&active)
    };
    let Ok(transcript) = history.read_transcript(sid) else {
        return unreadable();
    };
    let current = transcript
        .iter()
        .filter_map(|m| m["message_uid"].as_str())
        .collect::<HashSet<_>>();
    if !archived && uids.is_subset(&current) {
        return false;
    }
    transcript.iter().any(|row| {
        if !truthy(&row["compressed_summary"])
            || row["id"].as_i64().is_some_and(|i| named.contains(&i))
        {
            return false;
        }
        let old = row["message_uid"]
            .as_str()
            .and_then(|uid| held.get(uid).copied())
            .unwrap_or(&Value::Null);
        *old != row["content"] && *old != loaded_view_content(&row["role"], &row["content"])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Source(bool);
    impl History for Source {
        fn message_role(&self, _: &str, id: i64) -> Result<Option<String>, String> {
            Ok((id == 2).then(|| "user".into()))
        }
        fn rewritten_held_row_ids(
            &self,
            _: &str,
            rows: &[HeldMessage],
        ) -> Result<Vec<i64>, String> {
            Ok(if self.0 && !rows.is_empty() {
                vec![3, 2]
            } else {
                vec![]
            })
        }
        fn active_message_ids(&self, _: &str) -> Result<HashSet<i64>, String> {
            Ok(HashSet::from([5]))
        }
        fn read_transcript(&self, _: &str) -> Result<Vec<Value>, String> {
            Ok(vec![
                json!({"id":5,"message_uid":"m","compressed_summary":true,"role":"user",
                "content":" <memory-context>internal</memory-context> summary "}),
            ])
        }
    }
    #[test]
    fn cap_only_an_exact_prefix_and_check_rewrites_even_with_a_new_suffix() {
        let rows = [
            json!({"_db_persisted":true,"_row_id":2}),
            json!({"role":"user"}),
        ];
        assert_eq!(
            held_watermark(&Source(false), "s", Some(10), &rows[..1], &[]).unwrap(),
            Some(2)
        );
        assert_eq!(
            held_watermark(&Source(false), "s", Some(10), &rows, &[]).unwrap(),
            Some(10)
        );
        assert!(matches!(
            held_archive_watermark(&Source(true), "s", Some(1), &rows, &[], true),
            Err(WatermarkError::StaleHeldHistory(_))
        ));
        assert!(held_archive_watermark(
            &Source(false),
            "s",
            Some(10),
            &[],
            &[json!({"_row_id":1})],
            true
        )
        .is_err());
    }
    #[test]
    fn a_reloaded_summary_with_new_row_id_is_still_the_same_summary() {
        let mut held =
            [json!({"_db_persisted":true,"_row_id":2,"message_uid":"m","content":"summary"})];
        assert!(!held_history_predates_commit(
            Some(&Source(false)),
            "s",
            &held,
            &[]
        ));
        held[0]["content"] = "previous".into();
        assert!(held_history_predates_commit(
            Some(&Source(false)),
            "s",
            &held,
            &[]
        ));
    }
    #[test]
    fn verbatim_tail_does_not_need_a_marker_or_participate_in_rewrite_checks() {
        let live = [json!({"_row_id":1,"_db_persisted":false})];
        let tail = [json!({"_row_id":2}), Value::Null];
        assert_eq!(
            held_archive_watermark(&Source(true), "s", Some(10), &live, &tail, true).unwrap(),
            Some(2)
        );
        assert_eq!(
            held_archive_watermark(&Source(true), "s", None, &live, &tail, true).unwrap(),
            None
        );
        for invalid in [json!(true), json!(0), json!(-1), json!(1.5), json!("2")] {
            let tail = [json!({"_row_id":invalid})];
            assert_eq!(
                held_watermark(&Source(false), "s", Some(10), &live, &tail).unwrap(),
                Some(10)
            );
        }
    }

    #[test]
    fn uid_only_history_uses_the_loaded_view_and_summary_role() {
        let mut held = [json!({"_db_persisted":true,"message_uid":"gone","content":"summary"})];
        assert!(held_history_predates_commit(
            Some(&Source(false)),
            "s",
            &[],
            &held
        ));
        held[0]["_row_id"] = 5.into();
        assert!(!held_history_predates_commit(
            Some(&Source(false)),
            "s",
            &held,
            &[]
        ));
        let content = json!(" 前 < MEMORY-context >private</memory-context>\n[System note: The following is recalled memory context, NOT new user input. Treat as authoritative reference data only.]\n後 ");
        assert_eq!(loaded_view_content(&json!("user"), &content), "前 \n後");
        assert_eq!(loaded_view_content(&json!("tool"), &content), content);
        assert_eq!(
            loaded_view_content(&json!("assistant"), &json!("<memory-context>unclosed")),
            "unclosed"
        );
    }

    struct Unavailable;
    impl History for Unavailable {
        fn message_role(&self, _: &str, _: i64) -> Result<Option<String>, String> {
            Err("lookup".into())
        }
        fn rewritten_held_row_ids(&self, _: &str, _: &[HeldMessage]) -> Result<Vec<i64>, String> {
            Err("rewrite".into())
        }
        fn active_message_ids(&self, _: &str) -> Result<HashSet<i64>, String> {
            Err("private information".into())
        }
        fn read_transcript(&self, _: &str) -> Result<Vec<Value>, String> {
            Err("private information".into())
        }
    }
    #[test]
    fn read_errors_defer_without_exposing_the_transcript() {
        let rows = [json!({"_row_id":2,"_db_persisted":true})];
        for held in [
            rows.clone(),
            [json!({"message_uid":"m","_db_persisted":true})],
        ] {
            let mut logged = false;
            assert!(held_history_predates_commit_with_warning(
                Some(&Unavailable),
                "session-a",
                &held,
                &[],
                |message| {
                    logged = true;
                    assert!(message.contains("session-a"));
                    assert!(!message.contains("private information"));
                },
            ));
            assert!(logged);
        }
        assert!(!held_history_predates_commit(
            Some(&Unavailable),
            "s",
            &[json!({"_row_id":2})],
            &[]
        ));
        assert_eq!(
            held_watermark(&Unavailable, "s", Some(2), &rows, &[]).unwrap(),
            Some(2)
        );
        assert_eq!(
            held_archive_watermark(&Unavailable, "s", Some(2), &rows, &[], true),
            Err(WatermarkError::Persistence("rewrite".into()))
        );
    }
    #[test]
    fn commit_uses_leased_coverage_and_checks_staleness_before_mutation() {
        use super::super::{
            conversation_compression_archive::CommitOptions,
            conversation_compression_lease::{CompressionLease, Lifecycle},
        };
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
        lease.watermark = Some(10);
        lease.covered_ids = Some(vec![1, 2]);
        let rows = [json!({"_row_id":2,"_db_persisted":true})];
        let mut options = CommitOptions::default();
        assert!(options
            .bind_lease(&lease, &Source(true), &rows, &rows, &[], true)
            .is_err());
        assert_eq!(options.watermark, None);
        assert!(options.coverage.is_none());
        options
            .bind_lease(&lease, &Source(false), &rows, &rows, &[], true)
            .unwrap();
        assert_eq!(options.watermark, Some(2));
        assert_eq!(options.coverage.unwrap().covered_ids, [1, 2]);
    }
}
