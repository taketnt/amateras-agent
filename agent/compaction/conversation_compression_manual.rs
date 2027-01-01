use super::assembly::fresh_compaction_message_copy;
use crate::hermes_cli::partial_compress::{
    extract_compress_flags, parse_partial_compress_args, rejoin_compressed_head_and_tail,
    split_history_for_partial_compress, summarize_compress_preview, DEFAULT_KEEP_LAST,
};
use serde_json::Value;

pub const MIN_MESSAGES: usize = 4;
pub const AGGRESSIVE_UNSUPPORTED:&str="--aggressive is not supported; use '/compress here [N]' to keep only recent exchanges, or /undo to drop turns.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompressRequest {
    pub preview: bool,
    pub aggressive: bool,
    pub partial: bool,
    pub keep_last: usize,
    pub focus_topic: Option<String>,
}
impl Default for CompressRequest {
    fn default() -> Self {
        Self {
            preview: false,
            aggressive: false,
            partial: false,
            keep_last: DEFAULT_KEEP_LAST,
            focus_topic: None,
        }
    }
}
pub fn parse_compress_args(raw: &str) -> CompressRequest {
    let (rest, preview, aggressive) = extract_compress_flags(raw);
    let (partial, keep_last, focus_topic) = parse_partial_compress_args(&rest);
    CompressRequest {
        preview,
        aggressive,
        partial,
        keep_last,
        focus_topic,
    }
}

pub fn summary_committed(summary: &Value) -> bool {
    summary.as_object().is_some_and(|m| !m.is_empty())
        && ["noop", "aborted", "refused_would_grow"]
            .iter()
            .all(|&k| match &summary[k] {
                Value::Null => true,
                Value::Bool(v) => !*v,
                Value::Number(n) => n.as_f64() == Some(0.),
                Value::String(s) => s.is_empty(),
                Value::Array(v) => v.is_empty(),
                Value::Object(v) => v.is_empty(),
            })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Preview,
    Compressed,
    LockSkipped,
    NothingToDo,
}
pub struct CompressResult {
    pub status: Status,
    pub before_messages: Vec<Value>,
    pub after_messages: Vec<Value>,
    pub before_tokens: usize,
    pub after_tokens: usize,
    pub request: CompressRequest,
    pub lines: Vec<String>,
    pub lock_holder: Option<String>,
    pub summary: Value,
}
impl CompressResult {
    pub fn committed(&self) -> bool {
        self.status == Status::Compressed && summary_committed(&self.summary)
    }
    pub fn removed(&self) -> isize {
        if self.committed() {
            self.before_messages.len() as isize - self.after_messages.len() as isize
        } else {
            0
        }
    }
}

pub enum Attempt {
    Locked(Option<String>),
    Compressed { rows: Vec<Value>, summary: Value },
}
pub trait CompressionEngine {
    fn estimate(&self, messages: &[Value]) -> usize;
    fn has_content(&self, _messages: &[Value]) -> bool {
        true
    }
    fn compress(
        &mut self,
        head: Vec<Value>,
        tail: &mut [Value],
        request: &CompressRequest,
        before_tokens: usize,
    ) -> Result<Attempt, String>;
    fn abandon_notification(&mut self);
}

fn copy_tail(row: &Value) -> Value {
    let mut fresh = fresh_compaction_message_copy(row);
    if row["_db_persisted"] != true {
        let Some(map) = fresh.as_object_mut() else {
            return fresh;
        };
        if let Some(id) = map
            .remove("_row_id")
            .filter(|v| v.as_u64().is_some_and(|i| i > 0))
        {
            let mut absorbed = map
                .remove("_absorbed_row_ids")
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            if !absorbed.contains(&id) {
                absorbed.push(id);
            }
            map.insert("_absorbed_row_ids".into(), Value::Array(absorbed));
        }
    }
    fresh
}

pub fn compress_now(
    engine: &mut impl CompressionEngine,
    history: &[Value],
    request: CompressRequest,
    skip_without_window: bool,
) -> Result<CompressResult, String> {
    let count = if history.is_empty() {
        0
    } else {
        engine.estimate(history)
    };
    let (head, tail) = if request.partial {
        split_history_for_partial_compress(history, request.keep_last)
    } else {
        history.split_at(history.len())
    };
    let mut result = CompressResult {
        status: Status::NothingToDo,
        before_messages: history.to_vec(),
        after_messages: history.to_vec(),
        before_tokens: count,
        after_tokens: count,
        request,
        lines: vec![],
        lock_holder: None,
        summary: Value::Null,
    };
    if result.request.preview {
        let report = summarize_compress_preview(
            history,
            result.request.partial,
            result.request.keep_last,
            result.request.focus_topic.as_deref(),
            count,
        );
        result.status = Status::Preview;
        result.lines = report["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        return Ok(result);
    }
    if result.request.aggressive {
        return Err(AGGRESSIVE_UNSUPPORTED.into());
    }
    if skip_without_window && !engine.has_content(head) {
        return Ok(result);
    }
    let mut verbatim: Vec<_> = tail.iter().map(copy_tail).collect();
    match engine.compress(head.to_vec(), &mut verbatim, &result.request, count) {
        Err(e) => {
            engine.abandon_notification();
            return Err(e);
        }
        Ok(Attempt::Locked(holder)) => {
            engine.abandon_notification();
            result.status = Status::LockSkipped;
            result.lock_holder = holder;
        }
        Ok(Attempt::Compressed { rows, summary }) => {
            result.after_messages = if verbatim.iter().any(|row| row["_db_persisted"] != true) {
                rejoin_compressed_head_and_tail(rows, tail)
            } else {
                rows
            };
            result.after_tokens = if result.after_messages.is_empty() {
                0
            } else {
                engine.estimate(&result.after_messages)
            };
            result.status = Status::Compressed;
            result.summary = summary;
        }
    }
    Ok(result)
}

pub fn render_compress_result(
    result: &CompressResult,
    prefix: &str,
    describe_lock: impl FnOnce(Option<&str>) -> String,
) -> Vec<String> {
    match result.status {
        Status::Preview => result
            .lines
            .iter()
            .map(|s| format!("{prefix}{s}"))
            .collect(),
        Status::LockSkipped => vec![format!(
            "{prefix}{}",
            describe_lock(result.lock_holder.as_deref())
        )],
        Status::NothingToDo => vec![format!("{prefix}Nothing to compress yet.")],
        Status::Compressed => ["headline", "token_line", "note"]
            .iter()
            .filter_map(|&k| result.summary[k].as_str().filter(|s| !s.is_empty()))
            .map(|s| format!("{prefix}{s}"))
            .collect(),
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    CompressRequest {
        preview => false,
        aggressive => false,
        partial => false,
        keep_last => 2,
        focus_topic => null,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        absorbed_row_ids ["_absorbed_row_ids"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Summary {
        aborted,
        headline,
        noop,
        note,
        refused_would_grow,
    }
}

crate::native::inputs::required! {
    Report {
        lines,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Summary {
        noop_or_aborted_or_refused_would_grow ["noop", "aborted", "refused_would_grow"],
    }
}

crate::native::inputs::edits! {
    Row {
        pop_row_id remove ["_row_id"] => null,
    }
}

crate::native::inputs::assign! {
    Row {
        set_absorbed_row_ids ["_absorbed_row_ids"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Mock {
        locked: bool,
        calls: usize,
        abandoned: bool,
    }
    impl CompressionEngine for Mock {
        fn estimate(&self, rows: &[Value]) -> usize {
            rows.len() * 10
        }
        fn compress(
            &mut self,
            _head: Vec<Value>,
            tail: &mut [Value],
            _request: &CompressRequest,
            _count: usize,
        ) -> Result<Attempt, String> {
            self.calls += 1;
            if self.locked {
                return Ok(Attempt::Locked(Some("other".into())));
            }
            assert_eq!(tail[0]["_absorbed_row_ids"], json!([4]));
            assert!(tail[0].get("_row_id").is_none());
            Ok(Attempt::Compressed {
                rows: vec![json!({"role":"assistant","content":"summary"})],
                summary: json!({"headline":"ok"}),
            })
        }
        fn abandon_notification(&mut self) {
            self.abandoned = true;
        }
    }
    #[test]
    fn preview_and_lock_leave_history_unchanged() {
        let mut mock = Mock {
            locked: true,
            calls: 0,
            abandoned: false,
        };
        let history = [json!({"role":"user","content":"text"})];
        let result =
            compress_now(&mut mock, &history, parse_compress_args("--preview"), false).unwrap();
        assert_eq!(result.status, Status::Preview);
        assert_eq!(mock.calls, 0);
        let result = compress_now(&mut mock, &history, CompressRequest::default(), false).unwrap();
        assert!(mock.abandoned);
        assert_eq!(result.after_messages, history);
        assert!(!result.committed());
    }
    #[test]
    fn partial_results_preserve_live_tail_identity() {
        let mut mock = Mock {
            locked: false,
            calls: 0,
            abandoned: false,
        };
        let history = [
            json!({"role":"user"}),
            json!({"role":"assistant"}),
            json!({"role":"user","_row_id":4}),
        ];
        let result =
            compress_now(&mut mock, &history, parse_compress_args("here 1"), false).unwrap();
        assert_eq!(result.removed(), 1);
        assert_eq!(result.after_messages[1], history[2]);
        assert!(!summary_committed(&json!({"refused_would_grow":true})));
    }
}
