use amateras_agent::{
    agent::{
        conversation_compression::CompressionProgress,
        turn_overflow::{Evidence, OverflowVerdict, Pass, Recovery},
    },
    gateway::{
        run_compression_hold::{DetachedHygiene, Holds},
        run_status_filter::compression_progress_for_surface,
        run_turn::HygieneFailure,
        run_turn_hygiene::*,
        run_turn_prepare::Route,
        session_state::SessionState,
    },
    persistence::sqlite::authority::coordination::SQLiteCoordinationRepository as Repo,
};
use rusqlite::Connection;
use serde_json::{json, Value};
fn repo(db: Connection) -> Repo {
    db.execute_batch("CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY);INSERT OR IGNORE INTO sessions(id) VALUES('a')").unwrap();
    db.execute("INSERT OR IGNORE INTO sessions(id) VALUES('b')", [])
        .unwrap();
    Repo::new(db).unwrap()
}
fn bind<'a>(db: &'a Repo, entry: &'a Value, state: &SessionState) -> HygieneSession<'a> {
    Route::default()
        .prepare_hygiene(db, entry, "room", state, &json!({}), false)
        .unwrap()
}
#[test]
fn durable_restart_and_rotation() {
    let dir = std::env::temp_dir().join(format!("hygiene-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("sessions.sqlite");
    for (i, seconds) in [300., 900., 2700., 2700.].into_iter().enumerate() {
        let db = repo(Connection::open(&file).unwrap());
        let sid = if i == 0 { "a" } else { "b" };
        let entry = json!({"session_id":sid,"session_key":"room"});
        let mut s = SessionState::default();
        let h = bind(&db, &entry, &s);
        assert_eq!(
            h.record_failure(&mut s, 100., HygieneFailure::IdleTimeout)
                .unwrap(),
            Some(seconds)
        );
        assert_eq!(s.persistent.hygiene_failure_streak, i as u64 + 1);
        let row = db.hygiene_cooldown(sid).unwrap().unwrap();
        assert_eq!(row.until, Some(100. + seconds));
        assert!(row.error.unwrap().contains("timed out"));
    }
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
#[test]
fn durable_rollback_and_independent_keys() {
    let db = repo(Connection::open_in_memory().unwrap());
    assert!(db
        .record_hygiene_failure("one", "missing", |_| 12., "timeout")
        .is_err());
    assert!(db
        .record_hygiene_failure("one", "a", |_| f64::NAN, "timeout")
        .is_err());
    assert_eq!(db.increment_hygiene_failure_streak("one").unwrap(), 1);
    assert_eq!(db.increment_hygiene_failure_streak("two").unwrap(), 1);
    assert_eq!(db.increment_hygiene_failure_streak("one").unwrap(), 2);
    db.reset_hygiene_failure_streak("one").unwrap();
    assert_eq!(db.increment_hygiene_failure_streak("one").unwrap(), 1);
    assert_eq!(db.increment_hygiene_failure_streak("two").unwrap(), 2);
    for _ in 0..2 {
        assert_eq!(db.increment_hygiene_failure_streak("").unwrap(), 1)
    }
}
#[test]
fn durable_only_material_commit_clears_backoff() {
    let db = repo(Connection::open_in_memory().unwrap());
    let mut s = SessionState::default();
    let e = json!({"session_key":"room","session_id":"a"});
    let h = bind(&db, &e, &s);
    let history = vec![json!({"role":"user"}); 4];
    let plan = |now, lock| h.plan(&history, 100, 100, |_| panic!(), now, lock);
    assert!(!plan(0., None).needs_compress);
    assert!(!plan(0., Some(true)).needs_compress);
    let p = plan(0., Some(false));
    assert!(p.needs_compress);
    h.record_failure(&mut s, 1., HygieneFailure::TotalCeiling)
        .unwrap();
    assert!(!plan(300., Some(false)).needs_compress);
    assert!(plan(301., Some(false)).needs_compress);
    let commit = |tokens, generation| Commit {
        sid: "a".into(),
        generation,
        tokens,
        rotated: false,
        in_place: true,
        committed: true,
        aborted: false,
        history: history.clone(),
    };
    assert!(h.adopt(&mut s, &p, commit(10, 9)).unwrap().is_none());
    h.adopt(&mut s, &p, commit(95, 0)).unwrap();
    assert_eq!(s.persistent.hygiene_failure_streak, 1);
    h.adopt(&mut s, &p, commit(94, 0)).unwrap();
    assert_eq!(s.persistent.hygiene_failure_streak, 0);
    assert!(plan(10., Some(false)).needs_compress);
    assert_eq!(db.increment_hygiene_failure_streak("room").unwrap(), 1);
}
#[test]
fn durable_hold_is_not_a_summary_failure() {
    let db = repo(Connection::open_in_memory().unwrap());
    let mut s = SessionState::default();
    let e = json!({"session_key":"room","session_id":"a"});
    let h = bind(&db, &e, &s);
    let mut holds = Holds::default();
    let job = || DetachedHygiene {
        session_id: "a".into(),
        generation: 0,
        holder: "worker".into(),
        route: [None, None, None],
        reserve: 0,
    };
    assert!(!holds.detach_hygiene("room", job(), 0., Some(1.), 3., |_| false));
    assert!(holds.detach_hygiene("room", job(), 0., Some(1.), 3., |_| true));
    assert!(!holds
        .settle_detached(&h, "other", &mut s, 5., false)
        .unwrap());
    assert!(holds
        .settle_detached(&h, "worker", &mut s, 5., false)
        .unwrap());
    assert!(holds.detached_hygiene("room").is_none());
    assert_eq!(db.hygiene_cooldown("a").unwrap().unwrap().until, Some(65.));
    assert_eq!(
        h.record_failure(&mut s, 10., HygieneFailure::IdleTimeout)
            .unwrap(),
        Some(300.)
    );
    s.persistent.run_generation += 1;
    assert_eq!(
        h.record_failure(&mut s, 20., HygieneFailure::IdleTimeout)
            .unwrap(),
        None
    );
}
#[test]
fn gate_progress_is_opt_in() {
    let status = CompressionProgress::Preflight {
        tokens: 123456,
        threshold: 100000,
    };
    assert!(compression_progress_for_surface("slack", &Value::Null, status).is_none());
    let text = compression_progress_for_surface(" API_SERVER ", &json!({}), status).unwrap();
    assert!(text.contains("123,456 tokens >= 100,000"));
    assert_eq!(
        compression_progress_for_surface(
            "slack",
            &json!({"compression":{"progress_notices":"ON"}}),
            status
        ),
        Some(text)
    );
    assert!(compression_progress_for_surface(
        "",
        &json!({"compression":{"progress_notices":"enabled"}}),
        status
    )
    .is_none());
}
#[test]
fn gate_progress_requires_more_than_five_percent() {
    for tokens in [0, 94, 95, 99, 100] {
        let mut r = Recovery::default();
        r.max_attempts = 2;
        assert!(matches!(
            r.recover_from_overflow("context_overflow", &[], &Evidence::default()),
            OverflowVerdict::Compress
        ));
        let mut pass = Pass {
            old_count: 2,
            new_count: 2,
            old_tokens: 100,
            new_tokens: tokens,
            ..Default::default()
        };
        assert_eq!(pass.progress().is_some(), tokens == 94);
        assert_eq!(
            matches!(r.finish_compression(&pass, None), OverflowVerdict::Restart),
            tokens == 94
        );
        pass.new_count = 1;
        assert_eq!(
            pass.progress(),
            Some(CompressionProgress::Messages {
                before: 2,
                after: 1
            })
        );
    }
}
#[test]
fn gate_wait_reasons() {
    let hs = HygieneSettings {
        max_hold: 900.,
        ..Default::default()
    };
    for (elapsed, idle, cancelled, expected) in [
        (4., 1., false, None),
        (30., 30., false, Some(HygieneFailure::IdleTimeout)),
        (600., 1., false, Some(HygieneFailure::TotalCeiling)),
        (1., 0., true, Some(HygieneFailure::CommitCancelled)),
    ] {
        assert_eq!(
            wait_for_summary(&hs, elapsed, idle, cancelled).failure(elapsed, &hs, cancelled),
            expected
        )
    }
    assert_eq!(
        amateras_agent::gateway::run::hygiene_cooldown_for_failure(100, 900.),
        3600.
    );
}

#[test]
fn contention_two_connections_serialize_failures() {
    let dir = std::env::temp_dir().join(format!("hygiene-race-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("sessions.sqlite");
    let left = repo(Connection::open(&file).unwrap());
    let right = repo(Connection::open(&file).unwrap());
    let barrier = std::sync::Barrier::new(2);
    let mut observed = std::thread::scope(|scope| {
        let record = |db: &Repo| {
            barrier.wait();
            (0..8)
                .map(|_| {
                    db.record_hygiene_failure("room", "a", |n| 100. + n as f64, "timeout")
                        .unwrap()
                })
                .collect::<Vec<_>>()
        };
        let worker = scope.spawn(move || record(&left));
        let mut all = record(&right);
        all.extend(worker.join().unwrap());
        assert_eq!(
            right.hygiene_cooldown("a").unwrap().unwrap().until,
            Some(116.)
        );
        all
    });
    observed.sort_unstable();
    assert_eq!(observed, (1..=16).collect::<Vec<_>>());
    drop(right);
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
