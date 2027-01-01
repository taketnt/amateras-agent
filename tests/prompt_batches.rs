#[path = "transfer/prompts.rs"]
pub mod fixture;
use fixture::*;

use std::sync::{mpsc::Receiver, Mutex};
struct Client {
    requests: Mutex<ServerRequests>,
    scope: Scope,
    actor: AuthorityConnection,
    rx: Receiver<Value>,
}
impl Client {
    fn new() -> Self {
        let mut requests = ServerRequests::default();
        let scope = scope();
        let (_, rx) = requests
            .register(scope.clone(), "srq-a", &questions(), &[1, 2])
            .unwrap();
        Self {
            requests: Mutex::new(requests),
            scope,
            actor: actor(),
            rx,
        }
    }
    fn viewer(&self, n: u64) -> Clarifications<'_> {
        Clarifications {
            scope: &self.scope,
            requests: &self.requests,
            transport: n,
        }
    }
    fn open(&self) -> Vec<Value> {
        self.viewer(1).open(&self.actor).unwrap()
    }
    fn reply(&self, v: Value) -> bool {
        self.viewer(1).answer(&self.actor, &v).unwrap()
    }
    fn step(&self, v: Value) -> ControlResult {
        self.viewer(1).lock_answer(&self.actor, &v)
    }
    fn done(&self) -> Value {
        self.rx.try_recv().unwrap()
    }
    fn pending(&self) {
        assert!(self.rx.try_recv().is_err());
        assert_eq!(self.open().len(), 1)
    }
    fn reject(&self, v: Value) {
        assert!(!self.reply(v));
        self.pending();
        assert!(self.reply(answer()));
    }
}

mod frames {
    use super::*;
    #[test]
    fn no_version() {
        let x = Client::new();
        let mut v = answer();
        v["jsonrpc"] = json!(null);
        x.reject(v);
    }
    #[test]
    fn numeric() {
        let x = Client::new();
        let mut v = answer();
        v["jsonrpc"] = json!(2);
        x.reject(v);
    }
    #[test]
    fn wrong_version() {
        let x = Client::new();
        let mut v = answer();
        v["jsonrpc"] = json!("1.0");
        x.reject(v);
    }
    #[test]
    fn method() {
        let x = Client::new();
        let mut v = answer();
        v["method"] = json!("clarify");
        x.reject(v);
    }
    #[test]
    fn method_null() {
        let x = Client::new();
        let mut v = answer();
        v["method"] = json!(null);
        x.reject(v);
    }
    #[test]
    fn wrong_id() {
        let x = Client::new();
        let mut v = answer();
        v["id"] = json!("srq-b");
        x.reject(v);
    }
    #[test]
    fn blank() {
        let x = Client::new();
        let mut v = answer();
        v["id"] = json!("");
        x.reject(v);
    }
    #[test]
    fn local() {
        let x = Client::new();
        let mut v = answer();
        v["id"] = json!("server-1");
        x.reject(v);
    }
    #[test]
    fn numeric_id() {
        let x = Client::new();
        let mut v = answer();
        v["id"] = json!(1);
        x.reject(v);
    }
    #[test]
    fn id_nil() {
        let x = Client::new();
        let mut v = answer();
        v["id"] = json!(null);
        x.reject(v);
    }
    #[test]
    fn both() {
        let x = Client::new();
        let mut v = answer();
        v["error"] = json!({"code":1});
        x.reject(v);
    }
    #[test]
    fn null_error() {
        let x = Client::new();
        let mut v = answer();
        v["error"] = json!(null);
        x.reject(v);
    }
    #[test]
    fn null_result() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!(null);
        x.reject(v);
    }
    #[test]
    fn array() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!([]);
        x.reject(v);
    }
    #[test]
    fn flag() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!(false);
        x.reject(v);
    }
    #[test]
    fn text() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!("yes");
        x.reject(v);
    }
    #[test]
    fn number() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!(1);
        x.reject(v);
    }
    #[test]
    fn extra() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!({"answers":{},"key":"a"});
        x.reject(v);
    }
    #[test]
    fn foreign() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!({"session_id":"other"});
        x.reject(v);
    }
}

mod bad_answers {
    use super::*;
    #[test]
    fn empty_text() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!("");
        x.reject(v);
    }
    #[test]
    fn array() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!([]);
        x.reject(v);
    }
    #[test]
    fn flag() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!(false);
        x.reject(v);
    }
    #[test]
    fn number() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!(2);
        x.reject(v);
    }
    #[test]
    fn unknown() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!({"x":"x"});
        x.reject(v);
    }
    #[test]
    fn unknown_with_known() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!({"one":"ok","three":"bad"});
        x.reject(v);
    }
    #[test]
    fn blank() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!({"":"x"});
        x.reject(v);
    }
    #[test]
    fn object() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!({"one":{}});
        x.reject(v);
    }
    #[test]
    fn list() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!({"one":[]});
        x.reject(v);
    }
    #[test]
    fn bool_value() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!({"two":true});
        x.reject(v);
    }
    #[test]
    fn number_value() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"] = json!({"two":2});
        x.reject(v);
    }
}

mod bad_outcome {
    use super::*;
    #[test]
    fn empty() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!("");
        x.reject(v);
    }
    #[test]
    fn upper() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!("SUBMITTED");
        x.reject(v);
    }
    #[test]
    fn old() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!("timeout");
        x.reject(v);
    }
    #[test]
    fn numeric() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!(1);
        x.reject(v);
    }
    #[test]
    fn flag() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!(false);
        x.reject(v);
    }
    #[test]
    fn list() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!([]);
        x.reject(v);
    }
    #[test]
    fn object() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!({});
        x.reject(v);
    }
    #[test]
    fn wrong() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!("done");
        x.reject(v);
    }
}

mod errors {
    use super::*;
    #[test]
    fn nil() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":null}));
    }
    #[test]
    fn number() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":1}));
    }
    #[test]
    fn text() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":"error"}));
    }
    #[test]
    fn list() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":[]}));
    }
    #[test]
    fn object() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":{}}));
    }
    #[test]
    fn bool_value() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":{"code":true}}));
    }
    #[test]
    fn string_code() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":{"code":"4404"}}));
    }
    #[test]
    fn null_code() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":{"code":null}}));
    }
    #[test]
    fn fraction() {
        let x = Client::new();
        x.reject(json!({"jsonrpc":"2.0","id":"srq-a","error":{"code":1.2}}));
    }
}

mod results {
    use super::*;
    #[test]
    fn submitted() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!("submitted");
        assert!(x.reply(v));
        assert_eq!(x.done()["outcome"], "submitted");
    }
    #[test]
    fn timed_out() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!("timed_out");
        assert!(x.reply(v));
        assert_eq!(x.done()["outcome"], "timed_out");
    }
    #[test]
    fn cancelled() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!("cancelled");
        assert!(x.reply(v));
        assert_eq!(x.done()["outcome"], "cancelled");
    }
    #[test]
    fn default_outcome() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["outcome"] = json!(null);
        assert!(x.reply(v));
        assert_eq!(x.done()["outcome"], "submitted");
    }
    #[test]
    fn blank() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["two"] = json!("");
        assert!(x.reply(v.clone()));
        assert_eq!(x.done()["answers"], v["result"]["answers"]);
    }
    #[test]
    fn skip() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["two"] = json!(null);
        assert!(x.reply(v.clone()));
        assert_eq!(x.done()["answers"], v["result"]["answers"]);
    }
    #[test]
    fn whitespace() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["two"] = json!("   ");
        assert!(x.reply(v.clone()));
        assert_eq!(x.done()["answers"], v["result"]["answers"]);
    }
    #[test]
    fn japanese() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["two"] = json!("回答");
        assert!(x.reply(v.clone()));
        assert_eq!(x.done()["answers"], v["result"]["answers"]);
    }
    #[test]
    fn multiline() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["two"] = json!("1\n2");
        assert!(x.reply(v.clone()));
        assert_eq!(x.done()["answers"], v["result"]["answers"]);
    }
    #[test]
    fn multiple() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["two"] = json!("a,b");
        assert!(x.reply(v.clone()));
        assert_eq!(x.done()["answers"], v["result"]["answers"]);
    }
    #[test]
    fn yes() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["two"] = json!("yes");
        assert!(x.reply(v.clone()));
        assert_eq!(x.done()["answers"], v["result"]["answers"]);
    }
    #[test]
    fn limit() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["one"] = json!("あ".repeat(16384));
        assert!(x.reply(v));
    }
    #[test]
    fn over() {
        let x = Client::new();
        let mut v = answer();
        v["result"]["answers"]["one"] = json!("あ".repeat(16385));
        x.reject(v);
    }
    #[test]
    fn no_outcome() {
        let x = Client::new();
        let mut v = answer();
        v["result"].as_object_mut().unwrap().remove("outcome");
        assert!(x.reply(v));
        assert_eq!(x.done()["outcome"], "submitted");
    }
    #[test]
    fn none() {
        let x = Client::new();
        let mut v = answer();
        v["result"] = json!({});
        assert!(x.reply(v));
        assert_eq!(x.done()["outcome"], "cancelled");
    }
}

mod locking {
    use super::*;
    #[test]
    fn no_request() {
        let x = Client::new();
        let mut v = lock();
        v["request_id"] = json!(null);
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn empty_request() {
        let x = Client::new();
        let mut v = lock();
        v["request_id"] = json!("");
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn number() {
        let x = Client::new();
        let mut v = lock();
        v["request_id"] = json!(1);
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn no_question() {
        let x = Client::new();
        let mut v = lock();
        v["question_id"] = json!(null);
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn empty_question() {
        let x = Client::new();
        let mut v = lock();
        v["question_id"] = json!("");
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn unknown_question() {
        let x = Client::new();
        let mut v = lock();
        v["question_id"] = json!("q");
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn boolean() {
        let x = Client::new();
        let mut v = lock();
        v["question_id"] = json!(true);
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn wrong_profile() {
        let x = Client::new();
        let mut v = lock();
        v["profile"] = json!("x");
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn extra() {
        let x = Client::new();
        let mut v = lock();
        v["session_id"] = json!("s");
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn null_value() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!(null);
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(x.open()[0]["params"]["answers"]["one"], json!(null));
    }
    #[test]
    fn yes() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!("yes");
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(x.open()[0]["params"]["answers"]["one"], json!("yes"));
    }
    #[test]
    fn blank() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!("");
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(x.open()[0]["params"]["answers"]["one"], json!(""));
    }
    #[test]
    fn cjk() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!("日本語");
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(x.open()[0]["params"]["answers"]["one"], json!("日本語"));
    }
    #[test]
    fn list() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!(["a", "b"]);
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(
            x.open()[0]["params"]["answers"]["one"],
            json!("[\"a\",\"b\"]")
        );
    }
    #[test]
    fn flag() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!(false);
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(x.open()[0]["params"]["answers"]["one"], json!("false"));
    }
    #[test]
    fn object() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!({"key":1});
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(
            x.open()[0]["params"]["answers"]["one"],
            json!("{\"key\":1}")
        );
    }
    #[test]
    fn numeric() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!(7);
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["two"]));
        assert_eq!(x.open()[0]["params"]["answers"]["one"], json!("7"));
    }
    #[test]
    fn absent() {
        let x = Client::new();
        let mut v = lock();
        v.as_object_mut().unwrap().remove("answer");
        x.step(v).unwrap();
        assert_eq!(x.open()[0]["params"]["answers"]["one"], "");
    }
    #[test]
    fn over() {
        let x = Client::new();
        let mut v = lock();
        v["answer"] = json!("a".repeat(16385));
        assert!(x.step(v).is_err());
        x.pending();
    }
    #[test]
    fn unknown_request() {
        let x = Client::new();
        let mut v = lock();
        v["request_id"] = json!("srq-old");
        assert_eq!(x.step(v).unwrap()["status"], "expired");
        x.pending();
    }
    #[test]
    fn reverse() {
        let x = Client::new();
        let mut v = lock();
        v["question_id"] = json!("two");
        assert_eq!(x.step(v).unwrap()["remaining"], json!(["one"]));
    }
}

mod partial {
    use super::*;
    #[test]
    fn answers() {
        let x = Client::new();
        x.step(lock()).unwrap();
        assert_eq!(x.open()[0]["params"]["answers"], json!({"one":"hello"}));
    }
    #[test]
    fn complete() {
        let x = Client::new();
        x.step(lock()).unwrap();
        assert!(x.reply(answer()));
        assert_eq!(x.done()["answers"], json!({"one":"hello","two":"b"}));
    }
    #[test]
    fn override_locked() {
        let x = Client::new();
        x.step(lock()).unwrap();
        let mut v = answer();
        v["result"]["answers"]["one"] = json!("new");
        assert!(x.reply(v));
        assert_eq!(x.done()["answers"]["one"], "new");
    }
    #[test]
    fn replace() {
        let x = Client::new();
        x.step(lock()).unwrap();
        let mut v = lock();
        v["answer"] = json!("other");
        x.step(v).unwrap();
        assert_eq!(x.open()[0]["params"]["answers"]["one"], "other");
    }
    #[test]
    fn final_lock() {
        let x = Client::new();
        x.step(lock()).unwrap();
        let mut v = lock();
        v["question_id"] = json!("two");
        assert_eq!(x.step(v).unwrap()["remaining"], json!([]));
        assert_eq!(x.done()["outcome"], "submitted");
        assert!(x.open().is_empty());
    }
    #[test]
    fn replay() {
        let x = Client::new();
        x.step(lock()).unwrap();
        x.reply(answer());
        assert!(!x.reply(answer()));
        assert_eq!(x.step(lock()).unwrap()["status"], "expired");
    }
    #[test]
    fn declined() {
        let x = Client::new();
        x.step(lock()).unwrap();
        x.reply(decline(4404));
        x.pending();
        assert!(x.viewer(2).answer(&x.actor, &decline(-32601)).unwrap());
        assert_eq!(
            x.done(),
            json!({"answers":{"one":"hello"},"outcome":"cancelled"})
        );
    }
    #[test]
    fn timed_out() {
        let x = Client::new();
        x.step(lock()).unwrap();
        x.requests
            .lock()
            .unwrap()
            .withdraw(&x.scope, "srq-a", true)
            .unwrap();
        assert_eq!(
            x.done(),
            json!({"answers":{"one":"hello"},"outcome":"timed_out"})
        );
    }
    #[test]
    fn interrupt() {
        let x = Client::new();
        x.step(lock()).unwrap();
        x.requests
            .lock()
            .unwrap()
            .withdraw(&x.scope, "srq-a", false)
            .unwrap();
        assert_eq!(x.done()["outcome"], "cancelled");
    }
    #[test]
    fn direct_error() {
        let x = Client::new();
        x.step(lock()).unwrap();
        assert!(x.reply(decline(500)));
        assert_eq!(x.done()["answers"]["one"], "hello");
    }
}

mod viewer {
    use super::*;
    #[test]
    fn one() {
        let x = Client::new();
        assert!(x.reply(decline(4404)));
        assert!(x.reply(decline(4404)));
        x.pending();
        assert!(x.viewer(2).answer(&x.actor, &answer()).unwrap());
    }
    #[test]
    fn unsupported() {
        let x = Client::new();
        assert!(x.reply(decline(-32601)));
        assert!(x.reply(decline(-32601)));
        x.pending();
        assert!(x.viewer(2).answer(&x.actor, &answer()).unwrap());
    }
    #[test]
    fn outside_decline() {
        let x = Client::new();
        assert!(!x.viewer(4).answer(&x.actor, &decline(4404)).unwrap());
        x.pending();
    }
    #[test]
    fn reconnect() {
        let x = Client::new();
        assert!(x.viewer(4).answer(&x.actor, &answer()).unwrap());
        assert_eq!(x.done()["outcome"], "submitted");
    }
    #[test]
    fn private() {
        let x = Client::new();
        assert!(!x.open()[0].to_string().contains("private"));
    }
    #[test]
    fn order() {
        let x = Client::new();
        assert_eq!(x.open()[0]["params"]["questions"][0]["qid"], "one");
    }
    #[test]
    fn batch() {
        let x = Client::new();
        assert_eq!(x.open()[0]["params"]["questions"][1]["multi_select"], true);
    }
    #[test]
    fn lookup() {
        let x = Client::new();
        assert_eq!(x.open()[0]["id"], "srq-a");
    }
    #[test]
    fn wire() {
        let x = Client::new();
        assert!(x.open()[0].get("jsonrpc").is_none());
    }
    #[test]
    fn new_subscription() {
        let x = Client::new();
        assert_eq!(x.viewer(3).open(&x.actor).unwrap(), x.open());
    }
}

mod fences {
    use super::*;
    #[test]
    fn old() {
        let mut x = Client::new();
        x.scope.stream_generation -= 1;
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn newer() {
        let mut x = Client::new();
        x.scope.stream_generation += 1;
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn other() {
        let mut x = Client::new();
        x.scope.session = "other".into();
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn profile() {
        let mut x = Client::new();
        x.scope.profile = "other".into();
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn closed() {
        let mut x = Client::new();
        x.actor.close();
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn detached() {
        let mut x = Client::new();
        x.actor.detach("s");
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn read() {
        let mut x = Client::new();
        x.actor = actor_with(json!(["session:read"]));
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn approve() {
        let mut x = Client::new();
        x.actor = actor_with(json!(["session:read", "session:approve"]));
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
    #[test]
    fn control() {
        let mut x = Client::new();
        x.actor = actor_with(json!(["session:read", "session:control"]));
        assert!(x.open().is_empty());
        assert!(!x.reply(answer()));
        assert!(x.step(lock()).is_err() || x.step(lock()).unwrap()["status"] == "expired");
        assert!(x.rx.try_recv().is_err());
    }
}
