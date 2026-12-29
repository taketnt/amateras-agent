//! A batch retains question order and never publishes internal question metadata.
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
pub struct Batch {
    pub(crate) questions: Vec<Value>,
    pub(crate) ids: Vec<String>,
}
impl Batch {
    pub fn new(questions: &[Value]) -> Result<Self, &'static str> {
        let mut ids = Vec::new();
        let mut wire = Vec::new();
        let mut seen = BTreeSet::new();
        for q in questions {
            let id = q["qid"]
                .as_str()
                .filter(|s| !s.is_empty() && seen.insert(*s))
                .ok_or("invalid_params")?;
            ids.push(id.into());
            let mut item = json!({});
            for k in ["qid", "question", "choices", "multi_select"] {
                if !q[k].is_null() {
                    item[k] = q[k].clone()
                }
            }
            wire.push(item)
        }
        if ids.is_empty() {
            return Err("invalid_params");
        }
        Ok(Self {
            questions: wire,
            ids,
        })
    }
    pub fn settle(&self, result: &Value) -> Value {
        let mut clean = Map::new();
        let Some(answers) = result["answers"].as_object() else {
            return json!({"answers":{},"outcome":"cancelled"});
        };
        for id in &self.ids {
            if let Some(v) = answers.get(id) {
                clean.insert(id.clone(), json!(v.as_str()));
            }
        }
        let outcome = match result["outcome"].as_str() {
            Some(s @ ("submitted" | "timed_out" | "cancelled")) => s,
            _ => "cancelled",
        };
        json!({"answers":clean,"outcome":outcome})
    }
}
pub fn ask_clarify_batch(
    questions: &[Value],
    live: bool,
    ask: impl FnOnce(&Batch) -> Option<Value>,
    interrupted: impl FnOnce() -> bool,
) -> Value {
    let cancelled = json!({"answers":{},"outcome":"cancelled"});
    if !live {
        return cancelled;
    }
    let Ok(batch) = Batch::new(questions) else {
        return cancelled;
    };
    match ask(&batch) {
        Some(v) => batch.settle(&v),
        None if interrupted() => cancelled,
        None => json!({"answers":{},"outcome":"timed_out"}),
    }
}

/// Bind a live viewer request to its authenticated stream generation. A disabled
/// deadline is represented by None rather than an immediate timeout.
pub fn ask_viewer_batch(
    questions: &[Value],
    requests: &std::sync::Mutex<super::session_server_requests::ServerRequests>,
    scope: &super::session_server_requests::Scope,
    request_id: &str,
    live: Option<&impl super::session_server_requests::RequestStream>,
    timeout_seconds: i64,
) -> Value {
    use super::session_server_requests::ask_viewer_result;
    let Some(stream) = live else {
        return json!({"answers":{},"outcome":"cancelled"});
    };
    let deadline =
        (timeout_seconds > 0).then(|| std::time::Duration::from_secs(timeout_seconds as u64));
    ask_clarify_batch(
        questions,
        true,
        |batch| ask_viewer_result(requests, scope, request_id, batch, stream, deadline),
        || stream.interrupted(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::session_server_requests::{RequestStream, Scope, ServerRequests, Viewer};
    use std::sync::Mutex;

    #[test]
    fn no_delivery_or_invalid_questions_never_prompt() {
        for (live, questions) in [
            (false, vec![json!({"qid":"a"})]),
            (true, vec![]),
            (true, vec![json!({"qid":"a"}), json!({"qid":"a"})]),
        ] {
            assert_eq!(
                ask_clarify_batch(&questions, live, |_| unreachable!(), || unreachable!()),
                json!({"answers":{},"outcome":"cancelled"})
            );
        }
    }
    #[test]
    fn timeout_and_cancellation_are_distinct() {
        let q = [json!({"qid":"a"})];
        for (interrupted, expected) in [(true, "cancelled"), (false, "timed_out")] {
            assert_eq!(
                ask_clarify_batch(&q, true, |_| None, || interrupted)["outcome"],
                expected
            );
        }
        let batch = Batch::new(&q).unwrap();
        assert_eq!(
            batch.settle(&json!({"answers":[],"outcome":"submitted"}))["outcome"],
            "cancelled"
        );
        assert_eq!(
            batch.settle(&json!({"answers":{"a":false,"x":"bad"},"outcome":"other"})),
            json!({"answers":{"a":null},"outcome":"cancelled"})
        );
    }
    struct Demo<'a> {
        requests: &'a Mutex<ServerRequests>,
        scope: &'a Scope,
    }
    impl RequestStream for Demo<'_> {
        fn recipients(&self) -> Vec<u64> {
            vec![12]
        }
        fn interrupted(&self) -> bool {
            false
        }
        fn cancel(&self, event: Value) {
            assert_eq!(event["reason"], "resolved");
        }
        fn write(&self, frame: &Value) -> bool {
            assert_eq!(frame["method"], "clarify");
            assert_eq!(
                frame["params"]["questions"],
                json!([
                    {"qid":"b","question":"B","multi_select":false},{"qid":"a","choices":["red","blue"]}
                ])
            );
            let viewer = Viewer {
                scope: self.scope,
                transport: 12,
                attached: true,
                respond: true,
            };
            assert!(self.requests.lock().unwrap().resolve(
                &viewer,
                &json!({
                    "id":frame["id"],"result":{"answers":{"a":"blue","b":"yes","extra":"ignored"}}
                })
            ));
            true
        }
    }
    #[test]
    fn viewer_receives_only_public_fields_and_missing_outcome_defaults_to_submitted() {
        let requests = Mutex::new(ServerRequests::default());
        let scope = Scope {
            profile: "p".into(),
            session: "s".into(),
            stream_generation: 1,
        };
        let stream = Demo {
            requests: &requests,
            scope: &scope,
        };
        let questions = [
            json!({"qid":"b","question":"B","choices":null,"multi_select":false,"internal":"omit"}),
            json!({"qid":"a","choices":["red","blue"]}),
        ];
        for timeout in [0, -1, 60] {
            assert_eq!(
                ask_viewer_batch(
                    &questions,
                    &requests,
                    &scope,
                    "srq-demo",
                    Some(&stream),
                    timeout
                ),
                json!({"outcome":"submitted","answers":{"a":"blue","b":"yes"}})
            );
        }
    }
}
