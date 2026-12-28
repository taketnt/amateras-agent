use amateras_agent::{agent::session_persistence::Session, Provider};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "amateras-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn db(&self) -> PathBuf {
        self.0.join("state.db")
    }
    fn session(&self) -> Session {
        Session::open(&self.db(), "s", true).unwrap()
    }
    fn command(&self, args: &[&str], home: Option<&str>, input: &str) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_amateras"));
        cmd.env_clear()
            .env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("HERMES_HOME", self.0.join("old"));
        if let Some(v) = home {
            cmd.env("AMATERAS_HOME", v);
        }
        let mut child = cmd
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
struct Mock(Value);
impl Provider for Mock {
    fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
        assert!(!self.0.is_null(), "unexpected provider call");
        Ok(self.0.take())
    }
}
fn answer() -> Mock {
    Mock(json!({"role":"assistant","content":"complete"}))
}
fn tool() -> Mock {
    Mock(
        serde_json::from_str(
            include_str!("../examples/replies.jsonl")
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap(),
    )
}
fn pause(d: &Dir) {
    let mut session = d.session();
    assert_eq!(
        session.turn("go", &mut tool(), 1).unwrap_err(),
        "step budget exhausted"
    );
    assert!(session.verdict().eligible());
}
#[test]
fn durable_reopen_isolated_and_once() {
    let d = Dir::new();
    pause(&d);
    let mut a = d.session();
    let mut b = d.session();
    assert_eq!(a.agent().todos.snapshot()["revision"], 1);
    assert_eq!(a.resume(&mut answer()).unwrap(), "complete");
    assert!(b
        .resume(&mut Mock(Value::Null))
        .unwrap_err()
        .contains("concurrently"));
    let mut session = d.session();
    assert_eq!(session.verdict().reason, "already_answered");
    assert!(session.resume(&mut Mock(Value::Null)).is_err());
    assert_eq!(session.agent().history().len(), 4);
    session.turn("next", &mut answer(), 1).unwrap();
    assert_eq!(d.session().agent().history().len(), 6);
    let other = Session::open(&d.db(), "other", true).unwrap();
    assert!(other.agent().history().is_empty());
    assert_eq!(other.agent().todos.snapshot()["revision"], 0);
}
#[test]
fn resume_never_dispatches() {
    let d = Dir::new();
    pause(&d);
    assert!(d.session().resume(&mut tool()).is_err());
    let mut reopened = d.session();
    assert_eq!(reopened.verdict().reason, "followup_already_started");
    assert!(reopened.resume(&mut Mock(Value::Null)).is_err());
    assert_eq!(reopened.agent().history().len(), 3);
}
#[test]
fn crash_before_results_is_not_replayed() {
    let d = Dir::new();
    let mut s = d.session();
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch("CREATE TRIGGER fail_tool BEFORE INSERT ON messages WHEN NEW.seq=2 BEGIN SELECT RAISE(ABORT,'forced failure'); END;").unwrap();
    assert!(s
        .turn("go", &mut tool(), 1)
        .unwrap_err()
        .contains("forced failure"));
    let mut saved = d.session();
    assert_eq!(saved.agent().history().len(), 2);
    assert_eq!(saved.agent().todos.snapshot()["revision"], 0);
    assert_eq!(saved.verdict().reason, "unanswered_tool_call");
    assert!(saved.resume(&mut Mock(Value::Null)).is_err());
    assert!(saved.turn("retry", &mut Mock(Value::Null), 1).is_err());
}
#[test]
fn refuse_other_database_and_deleted_rows() {
    let d = Dir::new();
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch("CREATE TABLE other(data TEXT)").unwrap();
    assert!(Session::open(&d.db(), "s", true).is_err());
    assert_eq!(
        db.query_row("SELECT count(*) FROM sqlite_master", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let d = Dir::new();
    pause(&d);
    rusqlite::Connection::open(d.db())
        .unwrap()
        .execute("DELETE FROM messages WHERE seq=1", [])
        .unwrap();
    assert!(Session::open(&d.db(), "s", false).is_err());
}
#[test]
fn home_and_override_in_separate_processes() {
    let d = Dir::new();
    let input = "{\"role\":\"assistant\",\"content\":\"ok\"}\n";
    assert!(d.command(&["chat", "go"], None, input).status.success());
    assert!(!d.0.join(".amateras").exists());
    for (home, folder) in [(None, ".amateras"), (Some("~/custom"), "custom")] {
        let out = d.command(&["chat", "--session", "sample", "go"], home, input);
        assert!(out.status.success(), "{:?}", out.stderr);
        assert!(d.0.join(folder).join("state.db").exists());
        let out = d.command(&["status", "sample"], home, "");
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["rows"],
            2
        );
    }
    assert!(!d.0.join(".hermes").exists());
    assert!(!d.0.join("old").exists());
}
#[test]
fn cli_recovery_has_no_tools() {
    let d = Dir::new();
    pause(&d);
    let out = d.command(
        &["resume", "s"],
        d.0.to_str(),
        "{\"role\":\"assistant\",\"content\":\"ok\"}\n",
    );
    assert!(out.status.success());
    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(lines[0]["tools"], json!([]));
    assert_eq!(lines[0]["messages"].as_array().unwrap().len(), 3);
    assert_eq!(lines[1]["answer"], "ok");
}

#[test]
fn retry_only_a_bare_identical_prompt() {
    let d = Dir::new();
    let out = d.command(&["chat", "--session", "s", "go"], d.0.to_str(), "");
    assert!(!out.status.success());
    let mut session = d.session();
    assert!(session
        .turn("different", &mut Mock(Value::Null), 1)
        .is_err());
    session.turn("go", &mut answer(), 1).unwrap();
    let saved = d.session();
    assert_eq!(saved.agent().history().len(), 2);
    assert_eq!(saved.agent().history()[0]["content"], "go");
}

#[test]
fn uncertain_effect_blocks_after_reopening() {
    let d = Dir::new();
    pause(&d);
    let db = rusqlite::Connection::open(d.db()).unwrap();
    let row =
        json!({"role":"tool","tool_call_id":"task1","effect_disposition":"unknown","content":"ok"});
    db.execute("UPDATE messages SET body=?1 WHERE seq=2", [row.to_string()])
        .unwrap();
    let mut s = d.session();
    assert_eq!(s.status()["reason"], "unverified_tool_result");
    assert!(s.resume(&mut Mock(Value::Null)).is_err());
}

#[cfg(feature = "extended")]
#[test]
fn checkpoint_cli_roundtrip() {
    let d = Dir::new();
    let input = include_str!("../examples/replies.jsonl");
    let (first, second) = input.split_once('\n').unwrap();
    let paused = d.command(&["step", "s", "go"], None, first);
    assert!(paused.status.success());
    let status: Value =
        serde_json::from_slice(&d.command(&["status", "s"], None, "").stdout).unwrap();
    assert_eq!(status["eligible"], true);
    let resumed = d.command(&["resume", "s"], None, second);
    assert!(resumed.status.success());
    assert!(String::from_utf8(resumed.stdout)
        .unwrap()
        .contains("Review started."));
}

#[test]
fn model_sees_call_order_without_rewriting_sqlite() {
    let d = Dir::new();
    let mut first = tool().0;
    let mut second = first["tool_calls"][0].clone();
    second["id"] = json!("task2");
    first["tool_calls"].as_array_mut().unwrap().push(second);
    let responses = vec![answer().0, first];
    struct Replies(Vec<Value>);
    impl Provider for Replies {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            Ok(self.0.pop().unwrap())
        }
    }
    d.session().turn("go", &mut Replies(responses), 2).unwrap();
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch("BEGIN; UPDATE messages SET seq=-seq WHERE seq IN (2,3); UPDATE messages SET seq=5+seq WHERE seq IN (-2,-3); COMMIT;").unwrap();
    let mut s = d.session();
    assert_eq!(s.agent().history()[2]["tool_call_id"], "task2");
    struct Verify;
    impl Provider for Verify {
        fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
            assert_eq!(history[2]["tool_call_id"], "task1");
            assert_eq!(history[3]["tool_call_id"], "task2");
            Ok(answer().0)
        }
    }
    s.turn("continue", &mut Verify, 1).unwrap();
    assert_eq!(d.session().agent().history()[2]["tool_call_id"], "task2");
}

#[test]
fn resume_checks_real_count_before_decoding() {
    let d = Dir::new();
    pause(&d);
    assert!(Session::open_with_limit(&d.db(), "s", false, 3)
        .unwrap()
        .verdict()
        .eligible());
    assert!(Session::open_with_limit(&d.db(), "s", false, 0).is_err());
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch("UPDATE sessions SET row_count=1; UPDATE messages SET body='bad';")
        .unwrap();
    assert!(Session::open_with_limit(&d.db(), "s", false, 2)
        .err()
        .unwrap()
        .contains("limit exceeded"));
}

#[test]
fn stop_fences_pending_resume_even_on_another_handle() {
    let d = Dir::new();
    pause(&d);
    let mut stale = d.session();
    for _ in 0..2 {
        assert!(d.command(&["stop", "s"], d.0.to_str(), "").status.success());
    }
    assert!(stale.resume(&mut Mock(Value::Null)).is_err());
    let mut s = d.session();
    assert_eq!(s.status()["phase"], "stopped");
    assert!(!s.verdict().eligible());
    assert!(s.resume(&mut Mock(Value::Null)).is_err());
    assert_eq!(s.agent().todos.snapshot()["revision"], 1);
}

#[test]
fn archive_is_reversible_and_only_matches_idle_completed_sessions() {
    let d = Dir::new();
    pause(&d);
    let mut stale = Session::open(&d.db(), "done", true).unwrap();
    stale.turn("hello", &mut answer(), 1).unwrap();
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch("UPDATE sessions SET updated_at=1;")
        .unwrap();
    Session::open(&d.db(), "recent", true)
        .unwrap()
        .turn("new", &mut answer(), 1)
        .unwrap();
    let run = |args: &[&str]| d.command(args, d.0.to_str(), "");
    assert!(!run(&["archive", "0", "--apply"]).status.success());
    for args in [&["archive", "7"][..], &["archive", "7", "--apply"]] {
        assert!(Session::open(&d.db(), "done", false).is_ok());
        let o = run(args);
        assert_eq!(
            serde_json::from_slice::<Value>(&o.stdout).unwrap()["sessions"],
            json!(["done"])
        );
    }
    assert!(Session::open(&d.db(), "done", true).is_err());
    assert!(d.session().verdict().eligible());
    assert!(
        amateras_agent::session_retention::archive_sessions(&d.db(), 7, true)
            .unwrap()
            .is_empty()
    );
    assert!(run(&["unarchive", "done"]).status.success());
    assert!(stale.turn("again", &mut Mock(Value::Null), 1).is_err());
    assert_eq!(
        Session::open(&d.db(), "done", false).unwrap().status()["rows"],
        2
    );
    assert!(
        amateras_agent::session_retention::archive_sessions(&d.db(), 7, false)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn v1_has_no_inferred_activity_date() {
    let d = Dir::new();
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch(r#"PRAGMA application_id=0x414d4154;
        PRAGMA user_version=1;
        CREATE TABLE sessions(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, phase TEXT NOT NULL,row_count INTEGER NOT NULL,todos TEXT NOT NULL);
        CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL,body TEXT NOT NULL, PRIMARY KEY(session_id,seq));
        INSERT INTO sessions VALUES('s',2,'complete',2,'{"revision":0,"todos":[]}');
        INSERT INTO messages VALUES('s',0,'{"role":"user","content":"hi"}'),('s',1,'{"role":"assistant","content":"hello"}');"#).unwrap();
    assert!(
        amateras_agent::session_retention::archive_sessions(&d.db(), 1, true)
            .unwrap()
            .is_empty()
    );
    assert_eq!(d.session().status()["rows"], 2);
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
}
