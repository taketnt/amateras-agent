#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::hermes_cli::import_record::*;
use serde_json::json;
use std::{fs, path::Path, sync::Arc};
use temp::Temp;
struct Probe;
impl Processes for Probe {
    fn start_time(&self, pid: u32) -> Option<i64> {
        (pid != 0).then_some(77)
    }
    fn exists(&self, pid: u32) -> bool {
        pid != 0
    }
}
fn journal(t: &Temp) -> Journal {
    Journal::new(t.0.clone(), Arc::new(Probe))
}
fn row(id: &str) -> Entry {
    Entry::parse(&json!({"pid":123,"action_id":id,"kind":"profiles","plain_restore_started":false,"result":{}})).unwrap()
}
fn finished(id: &str) -> Entry {
    let mut e = row(id);
    e.exit_code = Some(0);
    e
}
fn original() -> Entry {
    let mut e = finished("old");
    e.keep_host = true;
    e.undo_archive = Some("prior.zip".into());
    e
}
fn save(t: &Temp, data: &[u8]) {
    fs::create_dir_all(t.0.join("backups")).unwrap();
    fs::write(record_path(&t.0), data).unwrap()
}

mod invalid {
    use super::*;
    #[test]
    fn none() {
        assert!(Entry::parse(&json!(null)).is_none())
    }
    #[test]
    fn string() {
        assert!(Entry::parse(&json!("abc")).is_none())
    }
    #[test]
    fn arr() {
        assert!(Entry::parse(&json!([])).is_none())
    }
    #[test]
    fn empty() {
        assert!(Entry::parse(&json!({})).is_none())
    }
    #[test]
    fn pid() {
        assert!(Entry::parse(&json!({"pid":null})).is_none())
    }
    #[test]
    fn neg() {
        assert!(Entry::parse(&json!({"pid":-1})).is_none())
    }
    #[test]
    fn float_pid() {
        assert!(Entry::parse(&json!({"pid":2.5})).is_none())
    }
    #[test]
    fn bool_pid() {
        assert!(Entry::parse(&json!({"pid":true})).is_none())
    }
    #[test]
    fn large() {
        assert!(Entry::parse(&json!({"pid":4294967296u64})).is_none())
    }
    #[test]
    fn action() {
        assert!(Entry::parse(&json!({"pid":2,"action_id":3})).is_none())
    }
    #[test]
    fn start() {
        assert!(Entry::parse(&json!({"pid":2,"start_time":false})).is_none())
    }
    #[test]
    fn exit() {
        assert!(Entry::parse(&json!({"pid":2,"exit_code":"1"})).is_none())
    }
    #[test]
    fn source() {
        assert!(Entry::parse(&json!({"pid":2,"source":[]})).is_none())
    }
    #[test]
    fn result() {
        assert!(Entry::parse(&json!({"pid":2,"result":[]})).is_none())
    }
    #[test]
    fn kind() {
        assert!(Entry::parse(&json!({"pid":2,"kind":{}})).is_none())
    }
    #[test]
    fn archive() {
        assert!(Entry::parse(&json!({"pid":2,"undo_archive":1})).is_none())
    }
}

mod destinations {
    use super::*;
    #[test]
    fn record() {
        assert!(protected_destination(Path::new("backups/imports.json")))
    }
    #[test]
    fn lock() {
        assert!(protected_destination(Path::new(
            "home/backups/imports.lock"
        )))
    }
    #[test]
    fn marker() {
        assert!(protected_destination(Path::new(
            "x/backups/.transfer-unfinished"
        )))
    }
    #[test]
    fn mixed() {
        assert!(protected_destination(Path::new("BackUps/IMPORTS.Json")))
    }
    #[test]
    fn parent() {
        assert!(!protected_destination(Path::new("imports.json")))
    }
    #[test]
    fn sibling() {
        assert!(!protected_destination(Path::new("other/imports.json")))
    }
    #[test]
    fn prefix() {
        assert!(!protected_destination(Path::new(
            "backups/imports.json.txt"
        )))
    }
    #[test]
    fn hidden() {
        assert!(!protected_destination(Path::new("backups/.imports.lock")))
    }
    #[test]
    fn nested() {
        assert!(!protected_destination(Path::new(
            "backups/sub/imports.lock"
        )))
    }
    #[test]
    fn empty() {
        assert!(!protected_destination(Path::new("")))
    }
    #[test]
    fn uppercase_marker() {
        assert!(protected_destination(Path::new(
            "BACKUPS/.TRANSFER-UNFINISHED"
        )))
    }
}

mod fields {
    use super::*;
    #[test]
    fn legacy() {
        assert!(
            Entry::parse(&json!({"pid":8}))
                .unwrap()
                .plain_restore_started
        )
    }
    #[test]
    fn explicit() {
        assert!(!row("a").plain_restore_started)
    }
    #[test]
    fn status() {
        assert_eq!(
            row("x").status(true),
            json!({"action_id":"x","running":true,"interrupted":false,"exit_code":null,"undo_archive":null})
        )
    }
    #[test]
    fn stopped() {
        assert_eq!(row("x").status(false)["interrupted"], true)
    }
    #[test]
    fn complete() {
        let v = finished("x").status(true);
        assert_eq!(v["exit_code"], 0);
        assert_eq!(v["running"], false);
        assert_eq!(v["interrupted"], false)
    }
    #[test]
    fn preserve() {
        let e = original();
        assert_eq!(Entry::parse(&e.value()), Some(e))
    }
    #[test]
    fn newest() {
        assert_eq!(find(&[row("x"), finished("x")], "x"), Some(&finished("x")))
    }
    #[test]
    fn missing() {
        assert!(find(&[row("a")], "b").is_none())
    }
    #[test]
    fn empty() {
        assert!(find(&[], "a").is_none())
    }
    #[test]
    fn archive() {
        assert_eq!(original().status(false)["undo_archive"], "prior.zip")
    }
    #[test]
    fn live_replace() {
        assert!(row("x").may_replace(true))
    }
    #[test]
    fn plain() {
        let mut r = finished("a");
        r.plain_restore_started = true;
        assert!(r.may_replace(false))
    }
    #[test]
    fn no_replace() {
        assert!(!finished("a").may_replace(false))
    }
    #[test]
    fn keep_host() {
        let mut r = original();
        r.undo_archive = None;
        r.plain_restore_started = true;
        assert!(!r.may_replace(false))
    }
    #[test]
    fn unseen() {
        assert!(!undo_superseded(&[original()], "missing", None, |_| true))
    }
    #[test]
    fn latest() {
        assert!(!undo_superseded(&[original()], "prior.zip", None, |_| {
            false
        }))
    }
    #[test]
    fn read_only() {
        assert!(!undo_superseded(
            &[original(), finished("b")],
            "prior.zip",
            None,
            |_| false
        ))
    }
    #[test]
    fn new_running() {
        assert!(undo_superseded(
            &[original(), row("b")],
            "prior.zip",
            None,
            |e| e.exit_code.is_none()
        ))
    }
    #[test]
    fn plain_replaced() {
        let mut e = finished("b");
        e.plain_restore_started = true;
        assert!(undo_superseded(&[original(), e], "prior.zip", None, |_| {
            false
        }))
    }
    #[test]
    fn failed_undo() {
        let mut e = original();
        e.exit_code = Some(1);
        e.source = Some("prior.zip".into());
        e.undo_archive = Some("next.zip".into());
        assert!(!undo_superseded(
            &[original(), e],
            "prior.zip",
            Some("next.zip"),
            |_| false
        ))
    }
    #[test]
    fn different_pending() {
        let mut e = original();
        e.exit_code = Some(1);
        e.source = Some("prior.zip".into());
        e.undo_archive = Some("next.zip".into());
        assert!(undo_superseded(
            &[original(), e],
            "prior.zip",
            Some("older.zip"),
            |_| false
        ))
    }
    #[test]
    fn no_pending() {
        let mut e = original();
        e.exit_code = Some(1);
        e.source = Some("prior.zip".into());
        e.undo_archive = Some("next.zip".into());
        assert!(undo_superseded(&[original(), e], "prior.zip", None, |_| {
            false
        }))
    }
    #[test]
    fn success() {
        let mut e = original();
        e.exit_code = Some(0);
        e.source = Some("prior.zip".into());
        e.undo_archive = Some("next.zip".into());
        assert!(undo_superseded(
            &[original(), e],
            "prior.zip",
            Some("next.zip"),
            |_| false
        ))
    }
    #[test]
    fn whitespace() {
        let mut e = original();
        e.exit_code = Some(1);
        e.source = Some("prior.zip".into());
        e.undo_archive = Some("next.zip".into());
        assert!(!undo_superseded(
            &[original(), e],
            "prior.zip",
            Some("  next.zip  "),
            |_| false
        ))
    }
}

mod history {
    use super::*;
    #[test]
    fn cap() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows.push(finished("25"));
        let a = retained(&rows, |_| false);
        assert_eq!(a.len(), 20);
        assert_eq!(a[0]["action_id"], "5")
    }
    #[test]
    fn small() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows.truncate(7);
        assert_eq!(retained(&rows, |_| false).len(), 7)
    }
    #[test]
    fn active() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0] = row("x");
        assert_eq!(retained(&rows, |e| e.exit_code.is_none()).len(), 21)
    }
    #[test]
    fn created() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].result = json!({"created":[{"name":"a"}]});
        assert_eq!(retained(&rows, |_| false).len(), 21)
    }
    #[test]
    fn undone() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].result = json!({"created":[{"name":"a"}],"undone":["a"]});
        assert_eq!(retained(&rows, |_| false).len(), 20)
    }
    #[test]
    fn other() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].result = json!({"created":[{"name":"a"}],"undone":["b"]});
        assert_eq!(retained(&rows, |_| false).len(), 21)
    }
    #[test]
    fn partial() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].result = json!({"created":[{"name":"a"},{"name":"b"}],"undone":["b"]});
        assert_eq!(retained(&rows, |_| false).len(), 21)
    }
    #[test]
    fn failed() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].result = json!({"failed":[{"name":"a"}]});
        assert_eq!(retained(&rows, |_| false).len(), 20)
    }
    #[test]
    fn malformed() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].result = json!({"created":[3]});
        assert_eq!(retained(&rows, |_| false).len(), 20)
    }
    #[test]
    fn nothing() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].result = json!({});
        assert_eq!(retained(&rows, |_| false).len(), 20)
    }
    #[test]
    fn wrong_kind() {
        let mut rows = (0..24)
            .map(|n| finished(&n.to_string()))
            .collect::<Vec<_>>();
        rows[0].kind = Some("restore".into());
        rows[0].result = json!({"created":[{"name":"a"}]});
        assert_eq!(retained(&rows, |_| false).len(), 20)
    }
}

mod store {
    use super::*;
    #[test]
    fn missing() {
        let t = Temp::new();
        let j = journal(&t);
        assert_eq!(j.lookup("a"), Err(404));
        assert!(j.running().unwrap().is_none())
    }
    #[test]
    fn missing_update() {
        let t = Temp::new();
        let j = journal(&t);
        assert_eq!(j.finish("x", 0), Err(404))
    }
    #[test]
    fn empty_id() {
        let t = Temp::new();
        let j = journal(&t);
        assert_eq!(j.reserve("", "profiles", None, || Ok(())), Err(400))
    }
    #[test]
    fn empty_kind() {
        let t = Temp::new();
        let j = journal(&t);
        assert_eq!(j.reserve("x", "", None, || Ok(())), Err(400))
    }
    #[test]
    fn blocked() {
        let t = Temp::new();
        let j = journal(&t);
        save(&t, b"[]");
        fs::write(t.0.join("backups/imports.lock"), b"other").unwrap();
        assert_eq!(j.reserve("x", "profiles", None, || Ok(())), Err(503));
        assert_eq!(
            fs::read(t.0.join("backups/imports.lock")).unwrap(),
            b"other"
        )
    }
    #[test]
    fn check() {
        let t = Temp::new();
        let j = journal(&t);
        assert_eq!(j.reserve("x", "profiles", None, || Err(422)), Err(422));
        assert_eq!(j.lookup("x"), Err(404));
        assert!(!t.0.join("backups/imports.lock").exists())
    }
    #[test]
    fn corrupt() {
        let t = Temp::new();
        let j = journal(&t);
        save(&t, b"broken");
        assert!(read_record(&t.0).is_empty());
        assert_eq!(j.reserve("x", "profiles", None, || Ok(())), Err(503));
        assert_eq!(fs::read(record_path(&t.0)).unwrap(), b"broken")
    }
    #[test]
    fn bom() {
        let t = Temp::new();
        let j = journal(&t);
        save(&t, b"\xef\xbb\xbf[{\"pid\":2}]");
        assert_eq!(read_record(&t.0).len(), 1);
        assert!(j.running().unwrap().is_some())
    }
    #[test]
    fn mixed() {
        let t = Temp::new();
        let j = journal(&t);
        save(&t, br#"[{"pid":2},false]"#);
        assert_eq!(read_record(&t.0).len(), 1);
        assert_eq!(j.running(), Err(503))
    }
    #[test]
    fn object() {
        let t = Temp::new();
        let j = journal(&t);
        save(&t, b"{}");
        assert_eq!(j.running(), Err(503))
    }
    #[test]
    fn pid_missing() {
        let t = Temp::new();
        let j = journal(&t);
        let mut r = row("x");
        r.pid = 0;
        assert!(!j.live(&r))
    }
    #[test]
    fn pid_reused() {
        let t = Temp::new();
        let j = journal(&t);
        let mut r = row("x");
        r.start_time = Some(79);
        assert!(!j.live(&r))
    }
    #[test]
    fn pid_known() {
        let t = Temp::new();
        let j = journal(&t);
        let mut r = row("x");
        r.start_time = Some(77);
        assert!(j.live(&r))
    }
    #[test]
    fn finished_pid() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(!j.live(&finished("x")))
    }
    #[test]
    fn concurrent() {
        let t = Temp::new();
        let j = journal(&t);
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let threads = (0..8)
            .map(|i| {
                let j = j.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    j.reserve(&i.to_string(), "profiles", None, || Ok(()))
                })
            })
            .collect::<Vec<_>>();
        let results = threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(results.iter().filter(|r| **r == Ok(true)).count(), 1);
        assert_eq!(results.iter().filter(|r| **r == Err(409)).count(), 7)
    }
}

mod admitted {
    use super::*;
    #[test]
    fn running() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert_eq!(
            j.running().unwrap().unwrap().action_id.as_deref(),
            Some("job")
        )
    }
    #[test]
    fn start_time() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert_eq!(j.lookup("job").unwrap().start_time, Some(77))
    }
    #[test]
    fn source() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert_eq!(j.lookup("job").unwrap().source.as_deref(), Some("archive"))
    }
    #[test]
    fn replay() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert_eq!(j.reserve("job", "profiles", None, || panic!()), Ok(false))
    }
    #[test]
    fn wrong_kind() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert_eq!(j.reserve("job", "restore", None, || panic!()), Err(409))
    }
    #[test]
    fn busy() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert_eq!(j.reserve("next", "restore", None, || panic!()), Err(409))
    }
    #[test]
    fn persist() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        j.update("job", |e| {
            e.result = json!({"count":2});
            Ok(())
        })
        .unwrap();
        assert_eq!(journal(&t).lookup("job").unwrap().result["count"], 2)
    }
    #[test]
    fn abort() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert_eq!(
            j.update("job", |e| {
                e.result = json!({"count":2});
                Err(409)
            }),
            Err(409)
        );
        assert_eq!(j.lookup("job").unwrap().result, json!({}))
    }
    #[test]
    fn release() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        j.finish("job", 0).unwrap();
        assert!(j.running().unwrap().is_none());
        assert_eq!(j.reserve("other", "restore", None, || Ok(())), Ok(true));
        assert!(j.lookup("other").unwrap().keep_host)
    }
    #[test]
    fn failure() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        j.finish("job", 1).unwrap();
        assert_eq!(j.lookup("job").unwrap().exit_code, Some(1))
    }
    #[test]
    fn twice() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        j.finish("job", 0).unwrap();
        assert_eq!(j.finish("job", 1), Err(409))
    }
    #[test]
    fn replay_after() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        j.finish("job", 0).unwrap();
        assert_eq!(
            journal(&t).reserve("job", "profiles", None, || panic!()),
            Ok(false)
        )
    }
    #[test]
    fn cleanup() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        assert!(!t.0.join("backups/imports.lock").exists());
        assert_eq!(fs::read_dir(t.0.join("backups")).unwrap().count(), 1)
    }
    #[test]
    fn private() {
        let t = Temp::new();
        let j = journal(&t);
        assert!(j
            .reserve("job", "profiles", Some("archive"), || Ok(()))
            .unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                record_path(&t.0).metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(read_record(&t.0).len(), 1)
    }
}
