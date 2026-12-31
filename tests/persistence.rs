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
        3
    );
}

use amateras_agent::session_retention::{archive_sessions, run_auto_archive};

fn old_complete(d: &Dir, id: &str) {
    Session::open(&d.db(), id, true)
        .unwrap()
        .turn("first", &mut answer(), 1)
        .unwrap();
    rusqlite::Connection::open(d.db())
        .unwrap()
        .execute("UPDATE sessions SET updated_at=1 WHERE id=?1", [id])
        .unwrap();
}

#[test]
fn pin_and_recover_only_automatic_archives() {
    let d = Dir::new();
    old_complete(&d, "manual");
    archive_sessions(&d.db(), 3, true).unwrap();
    old_complete(&d, "fixed");
    old_complete(&d, "auto");
    pause(&d);
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute("UPDATE sessions SET updated_at=1 WHERE id='s'", [])
        .unwrap();
    assert!(d
        .command(&["pin", "fixed"], d.0.to_str(), "")
        .status
        .success());
    assert_eq!(archive_sessions(&d.db(), 3, false).unwrap(), ["auto"]);
    assert_eq!(
        run_auto_archive(&d.db(), 3),
        json!({"skipped":false,"archived":1})
    );
    assert!(Session::open(&d.db(), "auto", false).is_err());
    assert!(Session::open_with_limit(&d.db(), "auto", true, 1).is_err());
    assert!(Session::open(&d.db(), "auto", false).is_err());
    assert_eq!(
        Session::open(&d.db(), "auto", true).unwrap().status()["rows"],
        2
    );
    assert!(Session::open(&d.db(), "manual", true).is_err());
    assert!(Session::open(&d.db(), "s", false)
        .unwrap()
        .verdict()
        .eligible());
    assert!(d
        .command(&["unpin", "fixed"], d.0.to_str(), "")
        .status
        .success());
    assert_eq!(archive_sessions(&d.db(), 3, false).unwrap(), ["fixed"]);
}

#[test]
fn zero_run_is_throttled_and_failed_sweep_rolls_back() {
    let d = Dir::new();
    drop(d.session());
    assert!(run_auto_archive(&d.db(), 0)["error"].is_string());
    assert_eq!(
        run_auto_archive(&d.db(), 3),
        json!({"skipped":false,"archived":0})
    );
    old_complete(&d, "old");
    assert_eq!(run_auto_archive(&d.db(), 3)["skipped"], true);
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch(
        "UPDATE state_meta SET value='bad';
        CREATE TRIGGER fail BEFORE INSERT ON state_meta BEGIN SELECT RAISE(ABORT,'fail'); END;",
    )
    .unwrap();
    assert!(run_auto_archive(&d.db(), 3)["error"].is_string());
    assert!(Session::open(&d.db(), "old", false).is_ok());
    db.execute_batch("DROP TRIGGER fail;").unwrap();
    assert_eq!(run_auto_archive(&d.db(), 3)["archived"], 1);
    db.execute_batch("UPDATE state_meta SET value=strftime('%s','now')-86400;")
        .unwrap();
    assert_eq!(run_auto_archive(&d.db(), 3)["skipped"], false);
}

#[test]
fn cli_sweep_is_opt_in_and_extended_only() {
    let d = Dir::new();
    old_complete(&d, "old");
    let input = "{\"role\":\"assistant\",\"content\":\"ok\"}\n";
    assert!(d
        .command(&["chat", "--session", "new", "first"], d.0.to_str(), input)
        .status
        .success());
    assert!(Session::open(&d.db(), "old", false).is_ok());
    let mut child = Command::new(env!("CARGO_BIN_EXE_amateras"))
        .env_clear()
        .env("AMATERAS_HOME", &d.0)
        .env("AMATERAS_AUTO_ARCHIVE_DAYS", "3")
        .args(["chat", "--session", "new", "second"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .ends_with("{\"answer\":\"ok\"}\n"));
    assert_eq!(
        Session::open(&d.db(), "old", false).is_err(),
        cfg!(feature = "extended")
    );
}

#[test]
fn v2_manual_archives_stay_hidden_after_upgrade() {
    let d = Dir::new();
    let db = rusqlite::Connection::open(d.db()).unwrap();
    db.execute_batch(r#"PRAGMA application_id=0x414d4154; PRAGMA user_version=2;
        CREATE TABLE sessions(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, phase TEXT NOT NULL,row_count INTEGER NOT NULL,todos TEXT NOT NULL,updated_at INTEGER,archived INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE messages(session_id TEXT NOT NULL REFERENCES sessions(id), seq INTEGER NOT NULL,body TEXT NOT NULL, PRIMARY KEY(session_id,seq));
        INSERT INTO sessions VALUES('v2',1,'complete',0,'{"revision":0,"todos":[]}',1,1);"#).unwrap();
    assert!(Session::open(&d.db(), "v2", true).is_err());
    amateras_agent::session_retention::unarchive_session(&d.db(), "v2").unwrap();
    assert!(Session::open(&d.db(), "v2", false).is_ok());
}

#[test]
fn unsupported_state_stops_before_session_creation() {
    let dir = Dir::new();
    drop(Session::open(&dir.db(), "original", true).unwrap());
    let db = rusqlite::Connection::open(dir.db()).unwrap();
    for key in ["state_compat.feature.v1.future", "state_compat.writer.v1"] {
        db.execute("INSERT INTO state_meta VALUES(?1,'broken')", [key])
            .unwrap();
        assert_eq!(
            Session::open(&dir.db(), "blocked", true).err().unwrap(),
            "incompatible_saved_state"
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM sessions WHERE id='blocked'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        db.execute("DELETE FROM state_meta WHERE key=?1", [key])
            .unwrap();
    }
    assert!(Session::open(&dir.db(), "original", false).is_ok());
}

#[cfg(unix)]
#[test]
fn symlinked_directory_opens_but_symlinked_database_is_refused() {
    use std::os::unix::fs::symlink;
    let d = Dir::new();
    fs::create_dir_all(d.0.join("real/home")).unwrap();
    symlink(d.0.join("real"), d.0.join("link")).unwrap();
    drop(Session::open(&d.0.join("link/home/state.db"), "s", true).unwrap());
    assert!(d.0.join("real/home/state.db").is_file());

    symlink(d.0.join("real/home/state.db"), d.db()).unwrap();
    assert!(Session::open(&d.db(), "s", true).is_err());
}

#[test]
fn overlapping_turn_warning_does_not_bypass_revision_fence() {
    #[derive(Default)]
    struct Listener(Vec<String>);
    impl Provider for Listener {
        fn session_warning(&mut self, text: String) {
            self.0.push(text);
        }
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            panic!("stale handle must not send")
        }
    }
    struct Nested(Session, Listener);
    impl Provider for Nested {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            let error = self.0.turn("other", &mut self.1, 1).unwrap_err();
            assert!(error.contains("concurrently"));
            Ok(json!({"role":"assistant","content":"first"}))
        }
    }
    let d = Dir::new();
    let mut first = d.session();
    let mut nested = Nested(d.session(), Listener::default());
    assert_eq!(first.turn("first", &mut nested, 1).unwrap(), "first");
    assert_eq!(nested.1 .0.len(), 1);
    assert!(!nested.1 .0[0].contains(d.0.to_string_lossy().as_ref()));
    assert_eq!(d.session().agent().history().len(), 2);
    assert!(nested
        .0
        .turn("retry", &mut nested.1, 1)
        .unwrap_err()
        .contains("concurrently"));
    assert_eq!(nested.1 .0.len(), 1);
}

#[test]
fn failed_resume_releases_diagnostic_registration() {
    struct Reject;
    impl Provider for Reject {
        fn session_warning(&mut self, _: String) {
            panic!("stale overlap");
        }
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            Err("declined".into())
        }
    }
    let d = Dir::new();
    pause(&d);
    let mut current = d.session();
    let mut stale = d.session();
    assert_eq!(current.resume(&mut Reject).unwrap_err(), "declined");
    assert!(stale
        .resume(&mut Reject)
        .unwrap_err()
        .contains("concurrently"));
}

fn continuation_chat(settings: Value, text: &str) -> Vec<Value> {
    let d = Dir::new();
    fs::write(
        d.0.join("config.yaml"),
        json!({"agent":settings}).to_string(),
    )
    .unwrap();
    let input = format!(
        "{}\n{}\n",
        json!({"role":"assistant","content":text}),
        json!({"role":"assistant","content":"Done."})
    );
    let out = d.command(&["chat", "review"], d.0.to_str(), &input);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
#[test]
fn continuation_cli_uses_local_config() {
    let rows = continuation_chat(json!({"intent_ack_continuation":true}), "I'll check.");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1]["messages"][1]["content"], "I'll check.");
    assert!(rows[1]["messages"][2]["content"]
        .as_str()
        .unwrap()
        .contains("Continue now"));
    assert!(rows[1].get("config").is_none());
    assert_eq!(rows[2]["answer"], "Done.");
}
#[test]
fn continuation_cli_honors_stall_opt_out() {
    let rows = continuation_chat(json!({"stall_guards":false}), "I'll now check.");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["answer"], "I'll now check.");
}
#[test]
fn continuation_cli_does_not_answer_a_question() {
    let rows = continuation_chat(
        json!({"intent_ack_continuation":"always"}),
        "I'll check. May I proceed?",
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["answer"], "I'll check. May I proceed?");
}
#[test]
fn continuation_survives_reopen() {
    let d = Dir::new();
    let input="{\"role\":\"assistant\",\"content\":\"I'll now check.\"}\n{\"role\":\"assistant\",\"content\":\"Done.\"}\n";
    let out = d.command(&["chat", "--session", "s", "go"], d.0.to_str(), input);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = d.session();
    let h = s.agent().history();
    assert_eq!(h.len(), 4);
    assert_eq!(h[1]["finish_reason"], "incomplete");
    assert_eq!(h[2]["role"], "user");
    assert_eq!(h[3]["content"], "Done.");
    assert_eq!(s.status()["phase"], "complete");
}
#[test]
fn continuation_custom_provider_requires_opt_in() {
    let d = Dir::new();
    let text = "I'll now check.";
    let mut m = Mock(json!({"role":"assistant","content":text}));
    assert_eq!(d.session().turn("go", &mut m, 1).unwrap(), text);
}

fn length_transcript(input: &str, session: bool) -> (Dir, Output, Vec<Value>) {
    let d = Dir::new();
    let args: &[&str] = if session {
        &["chat", "--session", "s", "go"]
    } else {
        &["chat", "go"]
    };
    let output = d.command(args, d.0.to_str(), input);
    let rows = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    (d, output, rows)
}

fn length_frame(first: &str) -> String {
    format!(
        "{}\n",
        json!({"choices":[{"finish_reason":"length","message":{"role":"assistant","content":first}}]})
    )
}

const LENGTH_END: &str =
    "{\"role\":\"assistant\",\"content\":\"end\",\"finish_reason\":\"stop\"}\n";

#[test]
fn length_cli_retry_is_ephemeral() {
    let (d, o, rows) = length_transcript(&(length_frame("start") + LENGTH_END), true);
    assert!(o.status.success(), "{:?}", o.stderr);
    assert_eq!(rows.len(), 3);
    assert!(rows[0].get("max_tokens").is_none());
    assert_eq!(rows[1]["max_tokens"], 8192);
    assert_eq!(
        rows[1]["messages"][1],
        json!({"role":"assistant","content":"start"})
    );
    assert_eq!(rows[1]["messages"][2]["role"], "user");
    assert!(!rows[1].to_string().contains("_length_continuation"));
    assert_eq!(rows[2]["answer"], "start\nend");
    let s = d.session();
    assert_eq!(s.status()["phase"], "complete");
    assert_eq!(s.agent().history().len(), 2);
    assert_eq!(s.agent().history()[1]["content"], "start\nend");
}

#[test]
fn length_cli_new_turn_has_no_retry_limit() {
    let (d, o, _) = length_transcript(&(length_frame("first") + LENGTH_END), true);
    assert!(o.status.success());
    let next = d.command(
        &["chat", "--session", "s", "again"],
        d.0.to_str(),
        LENGTH_END,
    );
    assert!(next.status.success());
    let first = std::str::from_utf8(&next.stdout)
        .unwrap()
        .lines()
        .next()
        .unwrap();
    let request: Value = serde_json::from_str(first).unwrap();
    assert!(request.get("max_tokens").is_none());
    assert_eq!(request["messages"].as_array().unwrap().len(), 3);
}

#[test]
fn length_cli_fourth_cut_stores_only_partial() {
    let (d, o, rows) = length_transcript(&length_frame("part").repeat(4), true);
    assert!(!o.status.success());
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|m| m.get("answer").is_none()));
    assert_eq!(rows[3]["max_tokens"], 32768);
    let s = d.session();
    assert_eq!(s.status()["phase"], "stopped");
    assert_eq!(s.status()["eligible"], false);
    assert_eq!(s.agent().history().len(), 2);
    assert_eq!(s.agent().history()[1]["content"], "part\npart\npart\npart");
    assert_eq!(s.agent().history()[1]["finish_reason"], "length");
}

#[test]
fn length_cli_eof_does_not_report_success() {
    let (d, o, rows) = length_transcript(&length_frame("prefix"), true);
    assert!(!o.status.success());
    assert_eq!(rows.len(), 2);
    let s = d.session();
    assert_eq!(s.status()["phase"], "stopped");
    assert_eq!(s.agent().history()[1]["content"], "prefix");
}

#[test]
fn length_cli_tool_batch_is_regenerated_before_dispatch() {
    let mut bad = tool().0;
    bad["finish_reason"] = json!("length");
    bad["tool_calls"][0]["function"]["arguments"] = json!("{\"private\":");
    let input = format!("{bad}\n{}", include_str!("../examples/replies.jsonl"));
    let (d, o, rows) = length_transcript(&input, true);
    assert!(o.status.success(), "{:?}", o.stderr);
    assert_eq!(rows[0]["messages"], rows[1]["messages"]);
    assert_eq!(rows[1]["max_tokens"], 8192);
    assert!(rows[2].get("max_tokens").is_none());
    assert_eq!(rows[3]["answer"], "Review started.");
    let s = d.session();
    assert_eq!(s.agent().todos.snapshot()["revision"], 1);
    assert_eq!(s.agent().history().len(), 4);
    assert!(!json!(s.agent().history()).to_string().contains("private"));
}

fn length_sse(delta: Value, finish: Option<&str>) -> String {
    let chunk = json!({"choices":[{"delta":delta,"finish_reason":finish}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

#[test]
fn length_cli_stream_seam_only_on_missing_finish() {
    let common = "語".repeat(32);
    let first = length_sse(json!({"content":format!("start{common}")}), None);
    let last = length_sse(json!({"content":format!("{common}end")}), Some("stop"));
    let (_, o, rows) = length_transcript(&(first + &last), false);
    assert!(o.status.success(), "{:?}", o.stderr);
    assert_eq!(rows[2]["answer"], format!("start{common}end"));
}

#[test]
fn length_cli_explicit_stream_limit_keeps_repetition() {
    let common = "x".repeat(36);
    let first = length_sse(json!({"content":common}), Some("length"));
    let last = length_sse(json!({"content":common}), Some("stop"));
    let (_, o, rows) = length_transcript(&(first + &last), false);
    assert!(o.status.success());
    assert_eq!(rows[2]["answer"], format!("{common}\n{common}"));
}

#[test]
fn length_cli_dropped_tools_never_dispatch() {
    let call = json!({"tool_calls":[{"index":0,"id":"a","function":{"name":"todo_list","arguments":"{\"private\":"}}]});
    let (d, o, rows) = length_transcript(&(length_sse(call, Some("length")) + LENGTH_END), true);
    assert!(o.status.success(), "{:?}", o.stderr);
    assert!(!rows[1].to_string().contains("private"));
    assert!(rows[1]["messages"].to_string().contains("smaller"));
    assert_eq!(d.session().agent().todos.snapshot()["revision"], 0);
    assert_eq!(rows[2]["answer"], "end");
}

#[test]
fn length_cli_invalid_completed_stream_fails_closed() {
    let call = json!({"tool_calls":[{"index":0,"id":"a","function":{"name":"todo_list","arguments":"{"}}]});
    let (_, o, rows) =
        length_transcript(&(length_sse(call, Some("tool_calls")) + LENGTH_END), false);
    assert!(!o.status.success());
    assert_eq!(rows.len(), 1);
}

#[test]
fn length_cli_reasoning_only_has_no_empty_assistant() {
    let first = json!({"role":"assistant","reasoning_content":"do not expose","content":null,"finish_reason":"length"});
    let (_, o, rows) = length_transcript(&format!("{first}\n{LENGTH_END}"), false);
    assert!(o.status.success(), "{:?}", o.stderr);
    assert!(!rows[1].to_string().contains("do not expose"));
    assert!(rows[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["role"] == "user"));
    assert_eq!(rows[2]["answer"], "end");
}

#[test]
fn length_stream_events_never_preview_private_continuation() {
    let d = Dir::new();
    let first = length_sse(json!({"content":"first\n<think>hidden"}), Some("length"));
    let tail = length_sse(
        json!({"content":"private second half</think>last"}),
        Some("stop"),
    );
    let out = d.command(
        &["chat", "--stream-events", "go"],
        d.0.to_str(),
        &(first + &tail),
    );
    let stderr = String::from_utf8(out.stderr).unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("first"));
    for text in [stderr.as_str(), stdout.as_str()] {
        assert!(!text.contains("private second half") && !text.contains("hidden"));
    }
    let answer: Value = serde_json::from_str(stdout.lines().last().unwrap()).unwrap();
    assert_eq!(answer["answer"], "first\nlast");
}

#[cfg(test)]
mod empty_recovery {
    use super::*;

    fn blank() -> Value {
        json!({"role":"assistant","content":null,"finish_reason":"stop"})
    }
    fn done() -> Value {
        json!({"role":"assistant","content":"done","finish_reason":"stop"})
    }
    fn transcript(replies: &[Value]) -> String {
        use std::fmt::Write;
        let mut input = String::new();
        for reply in replies {
            writeln!(input, "{reply}").unwrap();
        }
        input
    }
    fn turn(d: &Dir, replies: &[Value]) -> (Vec<Value>, String) {
        let input = transcript(replies);
        let out = d.command(&["chat", "--stream-events", "go"], d.0.to_str(), &input);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{stderr}");
        let rows = std::str::from_utf8(&out.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (rows, stderr)
    }
    fn session(d: &Dir, replies: &[Value]) -> Vec<Value> {
        let input = transcript(replies);
        let out = d.command(&["chat", "--session", "s", "go"], d.0.to_str(), &input);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::str::from_utf8(&out.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    #[test]
    fn local_budget_and_cost_warning() {
        let d = Dir::new();
        fs::write(
            d.0.join("config.yaml"),
            r#"{"agent":{"empty_response_guard":{"cost_threshold_usd":0.10}}}"#,
        )
        .unwrap();
        let first = json!({"choices":[{"message":blank(),"finish_reason":"stop"}],
            "usage":{"prompt_tokens":500,"completion_tokens":2,"cost_usd":0.12}});
        let (rows, stderr) = turn(&d, &[first.clone(), first, done()]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2]["answer"], "(empty)");
        let events: Vec<Value> = stderr
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["event"], "warning");
        assert!(events[0]["text"].as_str().unwrap().contains("1/1"));
        assert!(events[1]["text"].as_str().unwrap().contains("0.2400 USD"));
        assert!(!json!(rows).to_string().contains("cost_usd"));
    }
    #[test]
    fn structured_reasoning_never_reaches_request_or_disk() {
        let d = Dir::new();
        let mut first = blank();
        first["reasoning_content"] = json!("private reasoning");
        let rows = session(&d, &[first, done()]);
        assert_eq!(rows.len(), 3);
        assert!(rows[1]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Do not keep thinking"));
        assert!(!json!(rows).to_string().contains("private reasoning"));
        let s = d.session();
        assert_eq!(s.agent().history().len(), 2);
        assert_eq!(s.agent().history()[0]["content"], "go");
        assert_eq!(s.agent().history()[1]["content"], "done");
        assert!(!json!(s.agent().history())
            .to_string()
            .contains("private reasoning"));
    }
    #[test]
    fn inline_thought_is_not_a_final_answer() {
        let d = Dir::new();
        let mut first = blank();
        first["content"] = json!("<think>private</think>");
        let (rows, stderr) = turn(&d, &[first, done()]);
        assert_eq!(rows[2]["answer"], "done");
        assert!(stderr.is_empty());
        assert!(!json!(rows).to_string().contains("private"));
    }
    #[test]
    fn housekeeping_answer_after_reopen() {
        let d = Dir::new();
        let mut first = tool().0;
        first["content"] = json!("Review started.");
        let rows = session(&d, &[first, blank()]);
        assert_eq!(rows[2]["answer"], "Review started.");
        let s = d.session();
        assert_eq!(s.status()["phase"], "complete");
        assert_eq!(s.agent().history()[3]["content"], "Review started.");
        assert_eq!(s.agent().todos.snapshot()["revision"], 1);
    }
    #[test]
    fn tool_hint_is_outbound_only() {
        let d = Dir::new();
        let rows = session(&d, &[tool().0, blank(), done()]);
        let req = &rows[2]["messages"][2];
        assert_eq!(req["role"], "tool");
        assert!(req["content"]
            .as_str()
            .unwrap()
            .contains("process the tool results"));
        let s = d.session();
        assert_eq!(s.agent().history().len(), 4);
        assert_eq!(s.agent().todos.snapshot()["revision"], 1);
        assert!(!s.agent().history()[2]["content"]
            .as_str()
            .unwrap()
            .contains("process the tool results"));
    }
    #[test]
    fn missing_call_repair_is_not_persisted() {
        let d = Dir::new();
        let mut missing = done();
        missing["content"] = json!("Starting task.");
        missing["finish_reason"] = json!("tool_calls");
        let rows = session(&d, &[missing, tool().0, done()]);
        assert!(rows[1]["messages"][2]["content"]
            .as_str()
            .unwrap()
            .contains("issue the actual tool call"));
        assert_eq!(rows[2]["messages"].as_array().unwrap().len(), 3);
        assert_eq!(d.session().agent().history().len(), 4);
    }
    #[test]
    fn terminal_sentinel_is_not_replayed_after_reopen() {
        let d = Dir::new();
        let first = json!({"role":"assistant","content":"","finish_reason":"stop","usage":{"prompt_tokens":3,"completion_tokens":0}});
        let rows = session(&d, &[first.clone(), first]);
        assert_eq!(rows[2]["answer"], "(empty)");
        let s = d.session();
        assert_eq!(s.agent().history()[1]["_empty_terminal_sentinel"], true);
        assert_eq!(s.status()["phase"], "complete");
        let next = session(&d, &[done()]);
        assert!(!next[0]["messages"].to_string().contains("(empty)"));
        assert_eq!(next[1]["answer"], "done");
        assert_eq!(d.session().agent().history().len(), 4);
    }
    #[test]
    fn interrupted_retry_is_stopped_without_synthetic_rows() {
        use amateras_agent::agent::{
            interrupt_control::InterruptControl, turn_response_check::TurnReply,
            turn_truncation::RetryOptions,
        };
        struct Interrupt;
        impl Provider for Interrupt {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                panic!("unexpected")
            }
            fn complete_for_turn(
                &mut self,
                _: &[Value],
                _: &InterruptControl,
                _: RetryOptions,
            ) -> Result<TurnReply, String> {
                TurnReply::from_response(blank(), &Value::Null, &Value::Null)
            }
            fn wait_for_empty_retry(&mut self, _: std::time::Duration, c: &InterruptControl) {
                c.request(None, true, None, None);
            }
        }
        let d = Dir::new();
        assert_eq!(
            d.session().turn("go", &mut Interrupt, 4).unwrap_err(),
            "turn interrupted"
        );
        let s = d.session();
        assert_eq!(s.status()["phase"], "stopped");
        assert_eq!(s.agent().history().len(), 1);
    }
}

#[cfg(test)]
mod validation_storage {
    use super::*;
    use rusqlite::Connection;
    use std::collections::VecDeque;

    struct Replies(VecDeque<Value>);
    impl Provider for Replies {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            self.0.pop_front().ok_or_else(|| "end of replies".into())
        }
    }
    fn drive(d: &Dir, replies: Vec<Value>) -> Result<String, String> {
        let steps = replies.len();
        d.session().turn("go", &mut Replies(replies.into()), steps)
    }
    fn connection(d: &Dir) -> Connection {
        Connection::open(d.db()).unwrap()
    }
    fn sql_int(d: &Dir, sql: &str) -> i64 {
        connection(d).query_row(sql, [], |row| row.get(0)).unwrap()
    }
    pub(super) fn dispatches(d: &Dir) -> i64 {
        if sql_int(
            d,
            "SELECT count(*) FROM sqlite_master WHERE name='tool_dispatch_attempts'",
        ) == 0
        {
            return 0;
        }
        sql_int(d, "SELECT count(*) FROM tool_dispatch_attempts")
    }
    fn bill(mut reply: Value, model: &str, input: i64, output: i64) -> Value {
        reply["model"] = json!(model);
        reply["usage"] =
            json!({"prompt_tokens":input,"completion_tokens":output,"cost_usd":"0.125"});
        reply
    }
    fn done() -> Value {
        answer().0
    }
    fn bad() -> Value {
        let mut m = tool().0;
        m["tool_calls"][0]["function"]["arguments"] = json!("{broken}");
        m
    }
    fn unknown() -> Value {
        let mut m = tool().0;
        m["tool_calls"][0]["function"]["name"] = json!("unknown");
        m
    }
    fn pair(mut a: Value, b: Value) -> Value {
        let mut call = b["tool_calls"][0].clone();
        call["id"] = json!("next");
        a["tool_calls"].as_array_mut().unwrap().push(call);
        a
    }

    #[test]
    fn new_session_has_empty_totals() {
        let d = Dir::new();
        let s = d.session().status();
        assert_eq!(s["usage"]["total_tokens"], 0);
        assert_eq!(s["usage"]["api_call_count"], 0);
        assert!(s["usage"]["estimated_cost_usd"].is_null());
    }

    #[test]
    fn reopen_retains_tokens_and_cost() {
        let d = Dir::new();
        let mut s = d.session();
        s.turn("go", &mut Mock(bill(done(), "local", 20, 7)), 1)
            .unwrap();
        let before = s.status();
        drop(s);
        let after = d.session().status();
        assert_eq!(before, after);
        assert_eq!(after["usage"]["total_tokens"], 27);
        assert_eq!(after["usage"]["estimated_cost_usd"], 0.125);
        assert_eq!(after["usage"]["cost_status"], "estimated");
    }

    #[test]
    fn reopen_does_not_restore_context_from_lifetime_totals() {
        let d = Dir::new();
        drive(&d, vec![bill(done(), "A", 20, 7)]).unwrap();
        let s = d.session();
        assert_eq!(s.agent().usage.session_prompt_tokens, 20);
        assert_eq!(s.agent().usage.last_prompt_size_tokens, 0);
        assert!(s.agent().usage.last_turn_usage.is_none());
    }

    #[test]
    fn same_database_separates_sessions() {
        let d = Dir::new();
        drive(&d, vec![bill(done(), "A", 10, 1)]).unwrap();
        let mut other = Session::open(&d.db(), "other", true).unwrap();
        other
            .turn("other", &mut Mock(bill(done(), "B", 20, 2)), 1)
            .unwrap();
        assert_eq!(other.status()["usage"]["total_tokens"], 22);
        assert_eq!(d.session().status()["usage"]["total_tokens"], 11);
    }

    #[test]
    fn two_models_retain_separate_estimates() {
        let d = Dir::new();
        drive(
            &d,
            vec![bill(tool().0, "A", 10, 2), bill(done(), "B", 30, 3)],
        )
        .unwrap();
        drive(&d, vec![bill(done(), "A", 4, 1)]).unwrap();
        let db = connection(&d);
        let read = |model: &str| {
            db.query_row(
            "SELECT api_call_count,input_tokens,output_tokens,cost_status,estimated_cost_usd FROM session_model_usage WHERE model=?1 AND task=''",
            [model],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?,r.get::<_,f64>(4)?))).unwrap()
        };
        assert_eq!(read("A"), (2, 14, 3, "estimated".into(), 0.25));
        assert_eq!(read("B"), (1, 30, 3, "estimated".into(), 0.125));
        let usage = d.session().status()["usage"].clone();
        assert_eq!(usage["total_tokens"], 50);
        assert_eq!(usage["estimated_cost_usd"], 0.375);
    }

    #[test]
    fn missing_model_follows_session_model_for_both_ledgers() {
        let d = Dir::new();
        drive(&d, vec![bill(tool().0, "A", 2, 2), bill(done(), "", 4, 3)]).unwrap();
        assert_eq!(sql_int(&d, "SELECT count(*) FROM session_model_usage"), 1);
        assert_eq!(
            sql_int(
                &d,
                "SELECT api_call_count FROM session_model_usage WHERE model='A' AND cost_status='estimated'"
            ),
            2
        );
    }

    #[test]
    fn free_response_preserves_explicit_zero() {
        let d = Dir::new();
        let mut m = done();
        m["usage"] = json!({"cost":0.0});
        drive(&d, vec![m]).unwrap();
        drive(&d, vec![done()]).unwrap();
        let s = d.session().status();
        assert_eq!(s["usage"]["estimated_cost_usd"], 0.);
        assert_eq!(s["usage"]["cost_status"], "estimated");
        assert_eq!(s["usage"]["api_call_count"], 2);
    }

    #[test]
    fn rereading_status_never_recounts() {
        let d = Dir::new();
        drive(&d, vec![bill(done(), "A", 4, 1)]).unwrap();
        for _ in 0..3 {
            assert_eq!(d.session().status()["usage"]["api_call_count"], 1);
        }
        assert_eq!(
            sql_int(&d, "SELECT api_call_count FROM session_model_usage"),
            1
        );
    }

    #[test]
    fn cache_and_reasoning_survive_reopen() {
        let d = Dir::new();
        let mut m = done();
        m["usage"] = json!({"prompt_tokens":80,"completion_tokens":12,
          "prompt_tokens_details":{"cached_tokens":25,"cache_write_tokens":10},
          "completion_tokens_details":{"reasoning_tokens":8}});
        drive(&d, vec![m]).unwrap();
        let s = d.session().agent().usage.snapshot();
        assert_eq!(s["input_tokens"], 45);
        assert_eq!(s["cache_read_tokens"], 25);
        assert_eq!(s["cache_write_tokens"], 10);
        assert_eq!(s["reasoning_tokens"], 8);
        assert_eq!(s["total_tokens"], 92);
    }

    #[test]
    fn usage_never_enters_sqlite_messages() {
        let d = Dir::new();
        let mut m = bill(tool().0, "A", 4, 1);
        m["usage"]["private"] = json!("not-for-history");
        drive(&d, vec![m, bill(done(), "B", 8, 2)]).unwrap();
        assert_eq!(sql_int(&d,"SELECT count(*) FROM messages WHERE json_type(body,'$.usage') IS NOT NULL OR instr(body,'not-for-history')>0"),0);
    }

    #[test]
    fn silent_retries_are_metered_without_tool_claims() {
        let d = Dir::new();
        let m = bill(bad(), "A", 10, 1);
        drive(&d, vec![m.clone(), m, bill(done(), "A", 20, 3)]).unwrap();
        let s = d.session();
        assert_eq!(s.agent().history().len(), 2);
        assert_eq!(s.status()["usage"]["api_call_count"], 3);
        assert_eq!(s.status()["usage"]["total_tokens"], 45);
        assert_eq!(dispatches(&d), 0);
    }

    #[test]
    fn feedback_round_has_no_unmatched_calls() {
        let d = Dir::new();
        let mut replies = vec![pair(tool().0, bad()); 3];
        replies.push(done());
        drive(&d, replies).unwrap();
        let s = d.session();
        let h = s.agent().history();
        assert_eq!(h.len(), 5);
        assert_eq!(h[2]["tool_call_id"], h[1]["tool_calls"][0]["id"]);
        assert_eq!(h[3]["tool_call_id"], h[1]["tool_calls"][1]["id"]);
        assert_eq!(s.agent().todos.snapshot()["revision"], 0);
        assert_eq!(dispatches(&d), 0);
    }

    #[test]
    fn only_corrected_call_has_dispatch_evidence() {
        let d = Dir::new();
        let mut replies = vec![bad(); 3];
        replies.extend([tool().0, done()]);
        drive(&d, replies).unwrap();
        let s = d.session();
        assert_eq!(dispatches(&d), 1);
        assert_eq!(sql_int(&d, "SELECT seq FROM tool_dispatch_attempts"), 3);
        assert_eq!(s.agent().todos.snapshot()["revision"], 1);
        assert_eq!(s.status()["usage"]["api_call_count"], 5);
    }

    #[test]
    fn unknown_first_slot_does_not_shift_valid_dispatch() {
        let d = Dir::new();
        drive(&d, vec![pair(unknown(), tool().0), done()]).unwrap();
        assert_eq!(dispatches(&d), 1);
        assert_eq!(sql_int(&d, "SELECT slot FROM tool_dispatch_attempts"), 1);
        assert_eq!(d.session().agent().todos.snapshot()["revision"], 1);
    }

    #[test]
    fn only_a_read_survives_invalid_json() {
        let d = Dir::new();
        let mut read = tool().0;
        read["tool_calls"][0]["function"]["arguments"] = Value::Null;
        drive(&d, vec![pair(read, bad()), done()]).unwrap();
        assert_eq!(dispatches(&d), 1);
        assert_eq!(sql_int(&d, "SELECT slot FROM tool_dispatch_attempts"), 0);
        assert_eq!(d.session().agent().todos.snapshot()["revision"], 0);
    }

    #[test]
    fn third_bad_name_is_not_committed_as_a_tool_call() {
        let d = Dir::new();
        assert!(drive(&d, vec![unknown(); 3]).is_err());
        let s = d.session();
        assert_eq!(s.status()["phase"], "stopped");
        assert_eq!(s.status()["usage"]["api_call_count"], 3);
        assert_eq!(s.agent().history().len(), 5);
        assert!(!s.verdict().eligible());
        assert_eq!(dispatches(&d), 0);
    }

    #[test]
    fn exhausted_arguments_leave_exactly_two_feedback_pairs() {
        let d = Dir::new();
        assert_eq!(
            drive(&d, vec![bad(); 9]).unwrap_err(),
            "malformed_tool_call"
        );
        let s = d.session();
        assert_eq!(s.status()["phase"], "stopped");
        assert_eq!(s.status()["usage"]["api_call_count"], 9);
        assert_eq!(s.agent().history().len(), 5);
        assert_eq!(dispatches(&d), 0);
    }

    #[test]
    fn truncated_write_stops_without_storing_arguments() {
        let d = Dir::new();
        let mut m = tool().0;
        m["tool_calls"][0]["function"]["arguments"] = json!("{\"private\":");
        assert_eq!(
            drive(&d, vec![m]).unwrap_err(),
            "truncated tool call arguments"
        );
        let s = d.session();
        assert_eq!(s.status()["phase"], "stopped");
        assert_eq!(s.agent().history().len(), 1);
        assert_eq!(dispatches(&d), 0);
        assert_eq!(s.status()["usage"]["api_call_count"], 1);
    }

    #[test]
    fn exhausted_silent_retry_is_not_resumable() {
        let d = Dir::new();
        assert_eq!(drive(&d, vec![bad()]).unwrap_err(), "step budget exhausted");
        let mut s = d.session();
        assert_eq!(s.status()["phase"], "stopped");
        assert!(s.resume(&mut answer()).is_err());
    }

    #[test]
    fn resume_updates_totals_without_dispatch() {
        let d = Dir::new();
        pause(&d);
        d.session()
            .resume(&mut Mock(bill(done(), "A", 4, 2)))
            .unwrap();
        let s = d.session();
        assert_eq!(s.status()["usage"]["api_call_count"], 2);
        assert_eq!(s.status()["usage"]["total_tokens"], 6);
        assert_eq!(dispatches(&d), 1);
    }

    #[test]
    fn rejected_resume_is_charged_once() {
        let d = Dir::new();
        pause(&d);
        assert!(d
            .session()
            .resume(&mut Mock(bill(tool().0, "A", 12, 3)))
            .is_err());
        assert!(d.session().resume(&mut answer()).is_err());
        assert_eq!(d.session().status()["usage"]["api_call_count"], 2);
        assert_eq!(dispatches(&d), 1);
    }

    #[test]
    fn answer_only_override_is_respected() {
        struct AnswerOnly;
        impl Provider for AnswerOnly {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                panic!("ordinary completion")
            }
            fn answer_only(&mut self, _: &[Value]) -> Result<Value, String> {
                Ok(bill(done(), "A", 5, 2))
            }
        }
        let d = Dir::new();
        pause(&d);
        d.session().resume(&mut AnswerOnly).unwrap();
        assert_eq!(d.session().status()["usage"]["total_tokens"], 7);
    }

    #[test]
    fn cli_status_exposes_usage_not_payload() {
        let d = Dir::new();
        let input = json!({"choices":[{"message":done(),"finish_reason":"stop"}],
          "usage":{"prompt_tokens":20,"completion_tokens":3,"cost":0.5,"private":"omit"}});
        let out = d.command(
            &["chat", "--session", "s", "go"],
            d.0.to_str(),
            &format!("{input}\n"),
        );
        assert!(out.status.success(), "{:?}", out.stderr);
        let status = d.command(&["status", "s"], d.0.to_str(), "");
        let s: Value = serde_json::from_slice(&status.stdout).unwrap();
        assert_eq!(s["usage"]["total_tokens"], 23);
        assert_eq!(s["usage"]["estimated_cost_usd"], 0.5);
        assert!(!s.to_string().contains("omit"));
    }

    #[test]
    fn cli_resume_preserves_envelope_usage() {
        let d = Dir::new();
        pause(&d);
        let input = json!({"choices":[{"message":done(),"finish_reason":"stop"}],
          "usage":{"prompt_tokens":10,"completion_tokens":4}});
        let out = d.command(&["resume", "s"], d.0.to_str(), &format!("{input}\n"));
        assert!(out.status.success(), "{:?}", out.stderr);
        assert_eq!(d.session().status()["usage"]["total_tokens"], 14);
        assert_eq!(dispatches(&d), 1);
    }

    #[test]
    fn cli_sse_usage_trailer_is_counted_once() {
        let d = Dir::new();
        let input = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4}}\n\n",
            "data: [DONE]\n\n"
        );
        let out = d.command(&["chat", "--session", "s", "go"], d.0.to_str(), input);
        assert!(out.status.success(), "{:?}", out.stderr);
        let s = d.session().status();
        assert_eq!(s["usage"]["api_call_count"], 1);
        assert_eq!(s["usage"]["total_tokens"], 16);
    }

    #[test]
    fn stale_turn_cannot_charge_another_writer() {
        struct Advance(PathBuf);
        impl Provider for Advance {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                Connection::open(&self.0)
                    .unwrap()
                    .execute("UPDATE sessions SET revision=revision+1 WHERE id='s'", [])
                    .unwrap();
                Ok(bill(tool().0, "A", 99, 2))
            }
        }
        let d = Dir::new();
        let error = d.session().turn("go", &mut Advance(d.db()), 2).unwrap_err();
        assert!(error.contains("concurrently"));
        assert_eq!(sql_int(&d, "SELECT api_call_count FROM sessions"), 0);
        assert_eq!(sql_int(&d, "SELECT count(*) FROM session_model_usage"), 0);
        assert_eq!(dispatches(&d), 0);
    }

    #[test]
    fn deleted_session_is_not_recreated_by_late_reply() {
        struct Delete(PathBuf);
        impl Provider for Delete {
            fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
                Connection::open(&self.0)
                    .unwrap()
                    .execute_batch("DELETE FROM messages;DELETE FROM sessions;")
                    .unwrap();
                Ok(bill(done(), "A", 8, 4))
            }
        }
        let d = Dir::new();
        assert!(d.session().turn("go", &mut Delete(d.db()), 1).is_err());
        assert_eq!(sql_int(&d, "SELECT count(*) FROM sessions"), 0);
    }

    #[test]
    fn model_ledger_failure_rolls_back_session_and_prevents_dispatch() {
        let d = Dir::new();
        let mut s = d.session();
        connection(&d)
            .execute_batch(
                "CREATE TRIGGER no_model BEFORE INSERT ON session_model_usage
            BEGIN SELECT raise(ABORT,'no model entry'); END;",
            )
            .unwrap();
        let error = s
            .turn("go", &mut Mock(bill(tool().0, "A", 9, 1)), 1)
            .unwrap_err();
        assert!(error.contains("no model entry"));
        assert_eq!(s.agent().usage.session_api_calls, 0);
        assert_eq!(d.session().status()["usage"]["api_call_count"], 0);
        assert_eq!(dispatches(&d), 0);
    }

    #[test]
    fn estimate_failure_rolls_back_both_ledgers() {
        let d = Dir::new();
        let mut s = d.session();
        connection(&d).execute_batch("CREATE TRIGGER fail_cost BEFORE UPDATE OF estimated_cost_usd ON session_model_usage
            BEGIN SELECT raise(ABORT,'no estimate'); END;").unwrap();
        let error = s
            .turn("go", &mut Mock(bill(tool().0, "A", 9, 1)), 1)
            .unwrap_err();
        assert!(error.contains("no estimate"));
        assert_eq!(sql_int(&d, "SELECT api_call_count FROM sessions"), 0);
        assert_eq!(sql_int(&d, "SELECT count(*) FROM session_model_usage"), 0);
        assert_eq!(dispatches(&d), 0);
    }

    #[test]
    fn overflow_never_converts_stored_integer_to_real() {
        let d = Dir::new();
        drive(&d, vec![bill(done(), "A", i64::MAX, 0)]).unwrap();
        assert!(drive(&d, vec![bill(done(), "A", 1, 0)]).is_err());
        assert_eq!(sql_int(&d, "SELECT input_tokens FROM sessions"), i64::MAX);
        assert_eq!(
            sql_int(&d, "SELECT input_tokens FROM session_model_usage"),
            i64::MAX
        );
        assert_eq!(d.session().status()["usage"]["api_call_count"], 1);
    }

    #[test]
    fn nonfinite_cost_sum_does_not_corrupt_database() {
        let d = Dir::new();
        let mut m = done();
        m["usage"] = json!({"cost":f64::MAX});
        drive(&d, vec![m.clone()]).unwrap();
        assert!(drive(&d, vec![m]).is_err());
        let s = d.session().status();
        assert_eq!(s["usage"]["api_call_count"], 1);
        assert_eq!(s["usage"]["estimated_cost_usd"], f64::MAX);
    }

    #[test]
    fn prior_usage_schema_upgrades_without_repricing() {
        let d = Dir::new();
        drive(&d, vec![bill(done(), "A", 12, 4)]).unwrap();
        connection(&d)
            .execute_batch(
                "
            ALTER TABLE sessions DROP COLUMN estimated_cost_usd;
            ALTER TABLE sessions DROP COLUMN cost_status;
            ALTER TABLE session_model_usage DROP COLUMN estimated_cost_usd;
            ALTER TABLE session_model_usage DROP COLUMN cost_status;
        ",
            )
            .unwrap();
        let old = d.session().status();
        assert_eq!(old["usage"]["total_tokens"], 16);
        assert!(old["usage"]["estimated_cost_usd"].is_null());
        drive(&d, vec![bill(done(), "A", 5, 1)]).unwrap();
        let s = d.session().status();
        assert_eq!(s["usage"]["total_tokens"], 22);
        assert_eq!(s["usage"]["api_call_count"], 2);
        assert_eq!(s["usage"]["cost_status"], "estimated");
        assert_eq!(
            sql_int(
                &d,
                "SELECT count(*) FROM session_model_usage WHERE cost_status='estimated'"
            ),
            1
        );
    }
}

mod provider_recovery {
    use super::{validation_storage::dispatches, *};

    fn busy(code: u16) -> Value {
        json!({"status_code":code,"headers":{"Retry-After":"0.002","Authorization":"secret-test-header"},
            "error":{"message":"private-test-message"},"usage":{"prompt_tokens":12,"completion_tokens":3,"cost_usd":"0.125"}})
    }
    fn input(replies: &[Value]) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for v in replies {
            writeln!(s, "{v}").unwrap();
        }
        s
    }
    fn chat(d: &Dir, s: &str, success: bool) -> (Vec<Value>, String) {
        let out = d.command(&["chat", "--session", "s", "go"], d.0.to_str(), s);
        let err = String::from_utf8(out.stderr).unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out.status.success(), success, "{stdout} {err}");
        let session = d.session();
        for value in [
            &stdout,
            &err,
            &json!(session.agent().history()).to_string(),
            &session.status().to_string(),
        ] {
            for private in [
                "private-test-message",
                "secret-test-header",
                "private-test-body",
            ] {
                assert!(!value.contains(private), "{value}");
            }
        }
        (
            stdout
                .lines()
                .map(|s| serde_json::from_str(s).unwrap())
                .collect(),
            err,
        )
    }
    fn configured(attempts: usize, cycles: usize) -> Dir {
        let d = Dir::new();
        fs::write(
            d.0.join("config.yaml"),
            json!({"agent":{"api_max_retries":attempts,"auto_recovery_cycles":cycles}}).to_string(),
        )
        .unwrap();
        d
    }
    #[test]
    fn transient_then_success_is_persisted_once() {
        let d = Dir::new();
        let mut ok = answer().0;
        ok["usage"] = json!({"prompt_tokens":4,"completion_tokens":1});
        let (rows, _) = chat(&d, &input(&[busy(429), ok]), true);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], rows[1]);
        assert_eq!(rows[2]["answer"], "complete");
        let first = d.session().status();
        assert_eq!(first["usage"]["api_call_count"], 2);
        assert_eq!(first["usage"]["total_tokens"], 20);
        assert_eq!(first["usage"]["cost_status"], "estimated");
        assert_eq!(first["phase"], "complete");
        assert_eq!(d.session().status()["usage"], first["usage"]);
        assert_eq!(d.session().agent().history().len(), 2);
        assert_eq!(dispatches(&d), 0);
    }
    #[test]
    fn failure_after_write_does_not_repeat_dispatch() {
        let d = Dir::new();
        let (rows, _) = chat(&d, &input(&[tool().0, busy(503), answer().0]), true);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1], rows[2]);
        assert_eq!(rows[1]["messages"].as_array().unwrap().len(), 3);
        assert_eq!(dispatches(&d), 1);
        let s = d.session();
        assert_eq!(s.agent().todos.snapshot()["revision"], 1);
        assert_eq!(s.agent().history().len(), 4);
        assert_eq!(s.status()["usage"]["api_call_count"], 3);
        assert!(!s.verdict().eligible());
    }
    #[test]
    fn failure_before_write_creates_no_phantom_dispatch() {
        let d = Dir::new();
        chat(&d, &input(&[busy(502), tool().0, answer().0]), true);
        assert_eq!(dispatches(&d), 1);
        assert_eq!(d.session().agent().todos.snapshot()["revision"], 1);
        assert_eq!(d.session().status()["usage"]["api_call_count"], 3);
    }
    #[test]
    fn failed_answer_after_tool_is_not_resumable() {
        let d = configured(1, 0);
        let (rows, _) = chat(&d, &input(&[tool().0, busy(503), tool().0]), false);
        assert_eq!(rows.len(), 2);
        assert_eq!(dispatches(&d), 1);
        assert_eq!(d.session().status()["phase"], "stopped");
        assert!(!d.session().verdict().eligible());
        assert_eq!(d.session().status()["usage"]["api_call_count"], 2);
    }
    #[test]
    fn normal_attempt_limit_counts_the_first_request() {
        let d = configured(3, 0);
        let (rows, _) = chat(
            &d,
            &input(&[busy(503), busy(503), busy(503), tool().0]),
            false,
        );
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|v| v == &rows[0]));
        assert_eq!(dispatches(&d), 0);
        let s = d.session().status();
        assert_eq!(s["phase"], "stopped");
        assert_eq!(s["usage"]["api_call_count"], 3);
        assert_eq!(s["usage"]["total_tokens"], 45);
    }
    #[test]
    fn response_cannot_raise_configured_attempt_limit() {
        let d = configured(1, 0);
        let mut e = busy(429);
        e["config"] = json!({"agent":{"api_max_retries":99,"auto_recovery_cycles":5}});
        let (rows, _) = chat(&d, &input(&[e, answer().0]), false);
        assert_eq!(rows.len(), 1);
        assert_eq!(d.session().status()["usage"]["api_call_count"], 1);
    }
    #[test]
    fn default_recovery_without_profile_overrides() {
        let d = Dir::new();
        let (rows, _) = chat(
            &d,
            &input(&[busy(503), busy(503), busy(503), answer().0]),
            true,
        );
        assert_eq!(rows.len(), 5);
        assert_eq!(d.session().status()["usage"]["api_call_count"], 4);
        assert_eq!(dispatches(&d), 0);
    }
    #[test]
    fn default_recovery_stops_after_five_cycles() {
        let d = Dir::new();
        fs::write(
            d.0.join("config.yaml"),
            r#"{"agent":{"api_max_retries":1}}"#,
        )
        .unwrap();
        let mut replies = vec![busy(503); 6];
        replies.push(tool().0);
        let (rows, _) = chat(&d, &input(&replies), false);
        assert_eq!(rows.len(), 6);
        assert_eq!(dispatches(&d), 0);
    }
    #[test]
    fn explicit_auto_recovery_runs_once() {
        let d = configured(1, 1);
        let (rows, _) = chat(&d, &input(&[busy(503), answer().0]), true);
        assert_eq!(rows.len(), 3);
        assert_eq!(d.session().status()["usage"]["api_call_count"], 2);
    }
    #[test]
    fn response_unauthorized_is_terminal() {
        let d = Dir::new();
        let (rows, err) = chat(&d, &input(&[busy(401), tool().0]), false);
        assert_eq!(rows.len(), 1);
        assert!(err.contains("401"));
        assert_eq!(d.session().agent().history().len(), 1);
        assert_eq!(dispatches(&d), 0);
    }
    #[test]
    fn continuation_reduced_only_on_the_wire() {
        let d = Dir::new();
        let limited = json!({"status_code":400,"message":"max_tokens is limited to 1024"});
        let (rows, _) = chat(
            &d,
            &(length_frame("start") + &input(&[limited, busy(503)]) + LENGTH_END),
            true,
        );
        assert_eq!(rows[1]["max_tokens"], 8192);
        assert_eq!(rows[2]["max_tokens"], 960);
        assert_eq!(rows[2]["messages"], rows[1]["messages"]);
        assert_eq!(rows[2], rows[3]);
        assert_eq!(rows[4]["answer"], "start\nend");
        let s = d.session();
        assert_eq!(s.status()["usage"]["api_call_count"], 4);
        assert_eq!(s.agent().history().len(), 2);
        assert_eq!(s.agent().history()[1]["content"], "start\nend");
    }
    #[test]
    fn failure_after_length_keeps_one_partial() {
        let d = Dir::new();
        chat(
            &d,
            &(length_frame("start") + &input(&[busy(403), tool().0])),
            false,
        );
        let s = d.session();
        assert_eq!(s.status()["phase"], "stopped");
        assert_eq!(s.agent().history().len(), 2);
        assert_eq!(s.agent().history()[1]["content"], "start");
        assert_eq!(dispatches(&d), 0);
    }
    #[test]
    fn drained_event_and_usage_frame_then_plain_reply() {
        let d = Dir::new();
        let s=format!("event: error\ndata: {}\n\ndata: {{\"choices\":[],\"usage\":{{\"prompt_tokens\":2,\"completion_tokens\":1}}}}\n\ndata: [DONE]\n\n{}",busy(503),LENGTH_END);
        let (rows, _) = chat(&d, &s, true);
        assert_eq!(rows[0], rows[1]);
        let s = d.session().status();
        assert_eq!(s["usage"]["api_call_count"], 2);
        assert_eq!(s["usage"]["total_tokens"], 3);
    }
    #[test]
    fn partial_stream_must_not_repeat() {
        let d = Dir::new();
        let s=format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"start\"}}}}]}}\n\nevent: error\ndata: {}\n\ndata: [DONE]\n\n{}\n",busy(503),tool().0);
        let (rows, _) = chat(&d, &s, false);
        assert_eq!(rows.len(), 1);
        assert_eq!(dispatches(&d), 0);
        assert_eq!(d.session().status()["usage"]["api_call_count"], 1);
        assert_eq!(d.session().agent().history().len(), 1);
    }
    #[test]
    fn incomplete_event_has_no_confirmed_usage() {
        let d = Dir::new();
        let (rows, _) = chat(&d, &format!("event: error\ndata: {}\n\n", busy(503)), false);
        assert_eq!(rows.len(), 1);
        assert_eq!(d.session().status()["usage"]["api_call_count"], 0);
    }
    #[test]
    fn invalid_json_does_not_retry() {
        let d = Dir::new();
        let (rows, _) = chat(&d, &format!("{{invalid\n{}\n", tool().0), false);
        assert_eq!(rows.len(), 1);
        assert_eq!(dispatches(&d), 0);
    }
    #[test]
    fn answer_only_resume_stays_single_shot() {
        let d = Dir::new();
        pause(&d);
        let out = d.command(
            &["resume", "s"],
            d.0.to_str(),
            &input(&[busy(503), tool().0]),
        );
        assert!(!out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap().lines().count(), 1);
        assert_eq!(dispatches(&d), 1);
        assert_eq!(d.session().agent().todos.snapshot()["revision"], 1);
    }
}

#[test]
fn provider_recovery_notifications() {
    let d = Dir::new();
    fs::write(
        d.0.join("config.yaml"),
        r#"{"agent":{"api_max_retries":2,"auto_recovery_cycles":1}}"#,
    )
    .unwrap();
    let err =
        json!({"status_code":503,"error":{"message":"private-test-message","retry_after":0.002}});
    let out = d.command(
        &["chat", "--stream-events", "go"],
        d.0.to_str(),
        &format!("{err}\n{err}\n{LENGTH_END}"),
    );
    let events = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{events}");
    assert!(events.contains("再要求"));
    assert!(events.contains("自動復旧 1/1"));
    assert!(!events.contains("private-test-message"));
    for line in events.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["event"], "warning");
    }
}

mod durable_outage {
    use super::*;
    use amateras_agent::agent::{
        interrupt_control::InterruptControl,
        provider_outage_budget::Route,
        turn_api_error::{Attempt, ProviderPolicy},
        turn_recovery::RetryPatch,
        turn_truncation::RetryOptions,
    };
    use rusqlite::Connection;
    use std::fmt::Write as _;

    fn record(d: &Dir) -> Value {
        let db = Connection::open(d.db()).unwrap();
        let text: String = db
            .query_row(
                "SELECT value FROM state_meta WHERE key GLOB 'provider_outage:s:*'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        serde_json::from_str(&text).unwrap()
    }
    fn input(d: &Dir, n: usize, ok: bool) -> Output {
        let mut raw = format!(
            "{}\n",
            json!({"status_code":503,"headers":{"Retry-After":"0.001"},"error":{"message":"busy"}})
        )
        .repeat(n);
        if ok {
            writeln!(raw, "{}", answer().0).unwrap()
        }
        d.command(&["chat", "--session", "s", "go"], d.0.to_str(), &raw)
    }
    fn dir() -> Dir {
        let d = Dir::new();
        fs::write(
            d.0.join("config.yaml"),
            r#"{"agent":{"api_max_retries":1}}"#,
        )
        .unwrap();
        d
    }

    #[test]
    fn default_cycles_close_record_on_exhaustion() {
        let d = dir();
        let out = input(&d, 6, true);
        assert!(!out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap().lines().count(), 6);
        let r = record(&d);
        assert_eq!(r["total_attempts"], 5);
        assert_eq!(r["remaining_attempts"], 0);
        assert_eq!(r["closed_reason"], "exhausted");
        assert_eq!(r["session_id"], "s");
    }

    #[test]
    fn recovered_route_gets_new_budget_after_reopen() {
        let d = dir();
        assert!(input(&d, 2, true).status.success());
        let r = record(&d);
        assert_eq!(r["remaining_attempts"], 3);
        assert_eq!(r["closed_reason"], "recovered");
        assert!(input(&d, 1, true).status.success());
        let next = record(&d);
        assert_eq!(next["remaining_attempts"], 4);
        assert_eq!(next["closed_reason"], "recovered")
    }

    #[test]
    fn resumed_open_record_keeps_its_old_limit() {
        let d = dir();
        assert!(input(&d, 1, true).status.success());
        let mut r = record(&d);
        r["closed_reason"] = Value::Null;
        r["closed_at"] = Value::Null;
        r["remaining_attempts"] = json!(1);
        let db = Connection::open(d.db()).unwrap();
        db.execute(
            "UPDATE state_meta SET value=? WHERE key GLOB 'provider_outage:s:*'",
            [r.to_string()],
        )
        .unwrap();
        let out = input(&d, 2, true);
        assert!(!out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap().lines().count(), 2);
        assert_eq!(record(&d)["closed_reason"], "exhausted")
    }

    #[test]
    fn disabled_and_successful_turns_create_no_record() {
        let d = dir();
        assert!(input(&d, 0, true).status.success());
        fs::write(
            d.0.join("config.yaml"),
            r#"{"agent":{"api_max_retries":1,"auto_recovery_cycles":0}}"#,
        )
        .unwrap();
        assert!(!input(&d, 1, true).status.success());
        let db = Connection::open(d.db()).unwrap();
        let n: i64 = db
            .query_row(
                "SELECT count(*) FROM state_meta WHERE key GLOB 'provider_outage:*'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(n, 0)
    }

    struct Host<'a> {
        dir: &'a Dir,
        stop: bool,
        calls: usize,
    }
    impl Provider for Host<'_> {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            panic!()
        }
        fn provider_policy(&self) -> ProviderPolicy {
            ProviderPolicy {
                attempts: 1,
                ..Default::default()
            }
        }
        fn outage_route(&self) -> Option<Route> {
            Some(Route::new(
                "local",
                "https://example.invalid/?token=private",
                "m",
            ))
        }
        fn attempt_for_turn(
            &mut self,
            _: &[Value],
            _: &InterruptControl,
            _: RetryOptions,
            _: &RetryPatch,
        ) -> Result<Attempt, String> {
            self.calls += 1;
            Attempt::from_response(
                json!({"status_code":503,"message":"busy"}),
                &Value::Null,
                &Value::Null,
            )
        }
        fn wait_for_provider_retry(&mut self, _: std::time::Duration, c: &InterruptControl) {
            let mut r = record(self.dir);
            assert_eq!(r["remaining_attempts"], 4);
            assert!(!r.to_string().contains("private"));
            if self.stop {
                c.request(None, true, None, None);
            } else {
                r["closed_reason"] = json!("stopped");
                r["closed_at"] = r["last_attempt_at"].clone();
                let db = Connection::open(self.dir.db()).unwrap();
                db.execute(
                    "UPDATE state_meta SET value=? WHERE key GLOB 'provider_outage:s:*'",
                    [r.to_string()],
                )
                .unwrap();
            }
        }
    }
    #[test]
    fn checks_interruption_and_concurrent_stop_before_releasing_retry() {
        for stop in [false, true] {
            let d = dir();
            let mut host = Host {
                dir: &d,
                stop,
                calls: 0,
            };
            let mut s = d.session();
            assert!(s.turn("go", &mut host, 5).is_err());
            assert_eq!(host.calls, 1);
            assert_eq!(record(&d)["closed_reason"], "stopped");
            assert_eq!(s.status()["phase"], "stopped")
        }
    }
}
