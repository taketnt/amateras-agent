#[path = "transfer/host.rs"]
mod support;
use amateras_agent::hermes_cli::web_routers::transfer::*;
use serde_json::{json, Value};
use std::fs;
use support::Machine;

use amateras_agent::hermes_cli::profile_transfer_receive::{Member, ReceiveHost, Received, MARKER};
use std::path::Path;
fn begin(h: &Machine) -> ImportWorker {
    let r = h.post("profiles", h.input()).unwrap();
    let w = h.pop();
    assert_eq!(r["action_id"], w.id());
    w
}
fn status(h: &Machine, id: &str) -> Value {
    h.get(&format!("transfer/profiles/status?action_id={id}"))
        .unwrap()
}
fn undo(h: &Machine, id: &str) -> Result<Value, u16> {
    h.post("profiles/undo", json!({"action_id":id}))
}
fn publish(h: &Machine, id: &str, name: &str) -> Value {
    let dir = h.root.join(name);
    fs::create_dir(&dir).unwrap();
    let token = "ab".repeat(16);
    fs::write(dir.join(MARKER), format!("{id}:{token}")).unwrap();
    json!({"name":name,"token":token,"pending":true})
}
fn done(h: &Machine, names: &[&str]) -> String {
    let w = begin(h);
    let id = w.id().to_owned();
    let mut r = Received::default();
    for name in names {
        r.created.push(publish(h, &id, name))
    }
    w.progress(&r).unwrap();
    w.finish(0).unwrap();
    id
}

mod admission {
    use super::*;
    #[test]
    fn unknown() {
        let h = Machine::new();
        assert_eq!(h.get("transfer/profiles/status?action_id=x"), Err(404))
    }
    #[test]
    fn required() {
        let h = Machine::new();
        assert_eq!(h.get("transfer/profiles/status"), Err(422))
    }
    #[test]
    fn no_id() {
        let h = Machine::new();
        assert_eq!(h.post("profiles/undo", json!({})), Err(404))
    }
    #[test]
    fn missing() {
        let h = Machine::new();
        assert_eq!(undo(&h, "none"), Err(404));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn size() {
        let h = Machine::new();
        let mut b = h.input();
        b["size"] = json!(0);
        assert_eq!(h.post("profiles", b), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn missing_size() {
        let h = Machine::new();
        let mut b = h.input();
        b["size"] = json!(null);
        assert_eq!(h.post("profiles", b), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn id() {
        let h = Machine::new();
        let mut b = h.input();
        b["upload_id"] = json!("a");
        assert_eq!(h.post("profiles", b), Err(404));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn key() {
        let h = Machine::new();
        let mut b = h.input();
        b["request_key"] = json!("");
        assert_eq!(h.post("profiles", b), Err(400));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn profiles() {
        let h = Machine::new();
        let mut b = h.input();
        b["profiles"] = json!([]);
        assert_eq!(h.post("profiles", b), Err(400));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn duplicate() {
        let h = Machine::new();
        let mut b = h.input();
        b["profiles"] =
            json!([{"archive_root":"a","name":"one"},{"archive_root":"b","name":"One"}]);
        assert_eq!(h.post("profiles", b), Err(400));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn reserved() {
        let h = Machine::new();
        let mut b = h.input();
        b["profiles"] = json!([{"archive_root":"a","name":"default"}]);
        assert_eq!(h.post("profiles", b), Err(400));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn not_configured() {
        let h = Machine::new();
        let b = h.input();
        h.configured.set(false);
        assert_eq!(h.post("profiles", b), Err(409))
    }
    #[test]
    fn rejected() {
        let h = Machine::new();
        let b = h.input();
        h.accept.set(false);
        assert_eq!(h.post("profiles", b), Err(503));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn reuse() {
        let h = Machine::new();
        let q = h.input();
        let r = h.post("profiles", q.clone()).unwrap();
        let again = h.post("profiles", q).unwrap();
        assert_eq!(again["replayed"], true);
        assert_eq!(again["action_id"], r["action_id"]);
        assert_eq!(h.workers.borrow().len(), 1);
    }
    #[test]
    fn duplicate_cleanup() {
        let h = Machine::new();
        let w = begin(&h);
        let q = h.input();
        let extra = h
            ._dir
            .0
            .join("backups")
            .join(upload_name(q["upload_id"].as_str().unwrap()).unwrap());
        assert!(extra.exists());
        assert_eq!(h.post("profiles", q).unwrap()["replayed"], true);
        assert!(!extra.exists());
        assert!(w.archive().exists())
    }
    #[test]
    fn completed_replay() {
        let h = Machine::new();
        let q = h.input();
        h.post("profiles", q.clone()).unwrap();
        h.pop().finish(0).unwrap();
        assert_eq!(h.post("profiles", q).unwrap()["replayed"], true);
        assert!(h.workers.borrow().is_empty())
    }
    #[test]
    fn concurrent() {
        let h = Machine::new();
        let w = begin(&h);
        let mut q = h.input();
        q["request_key"] = json!("other");
        assert_eq!(h.post("profiles", q.clone()), Err(409));
        w.finish(0).unwrap();
        assert!(h.post("profiles", q).is_ok())
    }
    #[test]
    fn busy_restore() {
        let h = Machine::new();
        let w = begin(&h);
        let mut q = h.input();
        q["request_key"] = json!("other");
        assert_eq!(h.post("restore", q), Err(409));
        assert!(w.archive().exists())
    }
    #[test]
    fn live_undo() {
        let h = Machine::new();
        let w = begin(&h);
        assert_eq!(undo(&h, w.id()), Err(409))
    }
    #[test]
    fn restore_undo() {
        let h = Machine::new();
        h.post("restore", h.input()).unwrap();
        let w = h.pop();
        let id = w.id().to_owned();
        w.finish(0).unwrap();
        assert_eq!(undo(&h, &id), Err(404))
    }
    #[test]
    fn new_after_error() {
        let h = Machine::new();
        drop(begin(&h));
        let mut b = h.input();
        b["request_key"] = Value::Null;
        assert!(h.post("profiles", b).is_ok())
    }
    #[test]
    fn rollback() {
        let h = Machine::new();
        let q = h.input();
        fs::write(h._dir.0.join("backups/imports.lock"), b"busy").unwrap();
        assert_eq!(h.post("profiles", q.clone()), Err(503));
        fs::remove_file(h._dir.0.join("backups/imports.lock")).unwrap();
        assert!(h.post("profiles", q).is_ok())
    }
}

mod active {
    use super::*;
    #[test]
    fn plan() {
        let h = Machine::new();
        let w = begin(&h);
        assert_eq!(
            w.plan(),
            &ImportPlan::Profiles(vec![("default".into(), "one".into())])
        )
    }
    #[test]
    fn data() {
        let h = Machine::new();
        let w = begin(&h);
        assert_eq!(fs::read(w.archive()).unwrap(), b"abc")
    }
    #[test]
    fn initial() {
        let h = Machine::new();
        let w = begin(&h);
        let r = status(&h, w.id());
        assert_eq!(r["running"], true);
        assert_eq!(r["name"], "profiles");
        assert_eq!(r["result"], json!({}));
        assert!(r["exit_code"].is_null())
    }
    #[test]
    fn empty_log() {
        let h = Machine::new();
        let w = begin(&h);
        let r = status(&h, w.id());
        assert_eq!(r["line_count"], 0);
        assert_eq!(r["lines"], json!([]))
    }
    #[test]
    fn progress() {
        let h = Machine::new();
        let w = begin(&h);
        let mut r = Received::default();
        r.created.push(json!({"name":"one"}));
        w.progress(&r).unwrap();
        assert_eq!(status(&h, w.id())["result"]["created"][0]["name"], "one")
    }
    #[test]
    fn persisted() {
        let h = Machine::new();
        let w = begin(&h);
        let mut r = Received::default();
        r.failed.push(json!({"name":"bad"}));
        w.progress(&r).unwrap();
        assert_eq!(
            Transfers::new(h.journal.clone()).status(w.id()).unwrap()["result"]["failed"],
            json!([{"name":"bad"}])
        )
    }
    #[test]
    fn logs() {
        let h = Machine::new();
        let w = begin(&h);
        w.line("first").unwrap();
        w.line("次").unwrap();
        assert_eq!(status(&h, w.id())["lines"], json!(["first", "次"]))
    }
    #[test]
    fn bounded() {
        let h = Machine::new();
        let w = begin(&h);
        for i in 0..52 {
            w.line(&i.to_string()).unwrap()
        }
        let r = status(&h, w.id());
        assert_eq!(r["lines"][0], "12");
        assert_eq!(r["lines"][39], "51");
        assert_eq!(r["line_count"], 52);
        assert_eq!(r["lines"].as_array().unwrap().len(), 40)
    }
    #[test]
    fn unicode() {
        let h = Machine::new();
        let w = begin(&h);
        w.line(&"日".repeat(5000)).unwrap();
        assert_eq!(
            status(&h, w.id())["lines"][0]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            4096
        )
    }
    #[test]
    fn no_undo_point() {
        let h = Machine::new();
        let w = begin(&h);
        assert_eq!(w.undo_point(&h.root), Err(409))
    }
    #[test]
    fn drop_cleanup() {
        let h = Machine::new();
        let w = begin(&h);
        let p = w.archive().to_owned();
        drop(w);
        assert!(!p.exists())
    }
    #[test]
    fn cleanup() {
        let h = Machine::new();
        let w = begin(&h);
        let p = w.archive().to_owned();
        w.finish(0).unwrap();
        assert!(!p.exists())
    }
    #[test]
    fn failed_cleanup() {
        let h = Machine::new();
        let w = begin(&h);
        let p = w.archive().to_owned();
        w.finish(2).unwrap();
        assert!(!p.exists())
    }
    #[test]
    fn drop_status() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        drop(w);
        assert_eq!(status(&h, &id)["exit_code"], 1)
    }
    #[test]
    fn finish() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        w.finish(0).unwrap();
        let r = status(&h, &id);
        assert_eq!(r["running"], false);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["interrupted"], false)
    }
    #[test]
    fn failure() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        w.finish(7).unwrap();
        assert_eq!(status(&h, &id)["exit_code"], 7)
    }
    #[test]
    fn restart() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        w.line("note").unwrap();
        w.finish(0).unwrap();
        let r = Transfers::new(h.journal.clone()).status(&id).unwrap();
        assert_eq!(r["line_count"], 0);
        assert_eq!(r["exit_code"], 0)
    }
}

mod undo_cases {
    use super::*;
    #[test]
    fn remove() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        let r = undo(&h, &id).unwrap();
        assert_eq!(r["ok"], true);
        assert_eq!(r["removed"], json!(["one"]));
        assert!(!dir.exists())
    }
    #[test]
    fn repeat() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        undo(&h, &id).unwrap();
        let r = undo(&h, &id).unwrap();
        assert_eq!(r["removed"], json!(["one"]));
        assert_eq!(r["lines"], json!([]));
        assert!(!dir.exists())
    }
    #[test]
    fn keep_recreated() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        undo(&h, &id).unwrap();
        fs::create_dir(&dir).unwrap();
        undo(&h, &id).unwrap();
        assert!(dir.is_dir())
    }
    #[test]
    fn absent() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(undo(&h, &id).unwrap()["removed"], json!(["one"]))
    }
    #[test]
    fn missing_marker() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        fs::remove_file(dir.join(MARKER)).unwrap();
        assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        assert!(dir.exists())
    }
    #[test]
    fn foreign() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        fs::write(dir.join(MARKER), b"someone-else").unwrap();
        let r = undo(&h, &id).unwrap();
        assert_eq!(r["ok"], false);
        assert_eq!(r["failed"][0]["name"], "one");
        assert!(dir.exists())
    }
    #[test]
    fn same_name() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        fs::rename(&dir, h.root.join("moved")).unwrap();
        fs::create_dir(&dir).unwrap();
        assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        assert!(dir.exists());
        assert!(h.root.join("moved").exists())
    }
    #[test]
    fn wrong_token() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        fs::write(dir.join(MARKER), format!("{id}:other")).unwrap();
        assert_eq!(undo(&h, &id).unwrap()["removed"], json!([]));
        assert!(dir.exists())
    }
    #[test]
    fn wrong_id() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        fs::write(dir.join(MARKER), format!("different:{}", "ab".repeat(16))).unwrap();
        assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        assert!(dir.exists())
    }
    #[test]
    fn regular_file() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        fs::remove_dir_all(&dir).unwrap();
        fs::write(&dir, b"keep").unwrap();
        assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        assert!(dir.is_file())
    }
    #[test]
    fn denied() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.remove.set(false);
        assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        assert!(dir.exists());
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn retry() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.remove.set(false);
        undo(&h, &id).unwrap();
        h.remove.set(true);
        assert_eq!(undo(&h, &id).unwrap()["ok"], true);
        assert!(!dir.exists())
    }
    #[test]
    fn status_record() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        undo(&h, &id).unwrap();
        assert!(!dir.exists());
        assert_eq!(status(&h, &id)["result"]["undone"], json!(["one"]))
    }
    #[test]
    fn unrelated() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        let other = h.root.join("other");
        fs::create_dir(&other).unwrap();
        undo(&h, &id).unwrap();
        assert!(!dir.exists());
        assert!(other.exists())
    }
    #[test]
    fn not_pending() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.journal
            .update(&id, |e| {
                e.result["created"][0]["pending"] = json!(false);
                Ok(())
            })
            .unwrap();
        assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        assert!(dir.exists())
    }
    #[test]
    fn identity_mismatch() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.journal
            .update(&id, |e| {
                e.result["created"][0]["identity"] = json!([0, 0]);
                Ok(())
            })
            .unwrap();
        assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        assert!(dir.exists())
    }
    #[test]
    fn real_identity() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = dir.metadata().unwrap();
            h.journal
                .update(&id, |e| {
                    e.result["created"][0]["identity"] = json!([meta.dev(), meta.ino()]);
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(undo(&h, &id).unwrap()["ok"], true);
        assert!(!dir.exists())
    }
    #[test]
    fn copied_marker() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = dir.metadata().unwrap();
            h.journal
                .update(&id, |e| {
                    e.result["created"][0]["identity"] = json!([meta.dev(), meta.ino()]);
                    Ok(())
                })
                .unwrap();
            let other = h.root.join("moved");
            fs::rename(&dir, &other).unwrap();
            fs::create_dir(&dir).unwrap();
            fs::copy(other.join(MARKER), dir.join(MARKER)).unwrap();
            assert_eq!(undo(&h, &id).unwrap()["ok"], false);
        }
        assert!(dir.exists());
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn default_name() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.journal
            .update(&id, |e| {
                e.result["created"][0]["name"] = json!("default");
                Ok(())
            })
            .unwrap();
        assert_eq!(undo(&h, &id), Err(409));
        assert!(dir.exists());
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn parent() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.journal
            .update(&id, |e| {
                e.result["created"][0]["name"] = json!("../else");
                Ok(())
            })
            .unwrap();
        assert_eq!(undo(&h, &id), Err(409));
        assert!(dir.exists());
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn blank() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.journal
            .update(&id, |e| {
                e.result["created"][0]["name"] = json!("");
                Ok(())
            })
            .unwrap();
        assert_eq!(undo(&h, &id), Err(409));
        assert!(dir.exists());
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn private() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.journal
            .update(&id, |e| {
                e.result["created"][0]["name"] = json!("_local");
                Ok(())
            })
            .unwrap();
        assert_eq!(undo(&h, &id), Err(409));
        assert!(dir.exists());
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn uppercase() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let dir = h.root.join("one");
        h.journal
            .update(&id, |e| {
                e.result["created"][0]["name"] = json!("One");
                Ok(())
            })
            .unwrap();
        assert_eq!(undo(&h, &id), Err(409));
        assert!(dir.exists());
        assert!(h.journal.running().unwrap().is_none())
    }
}

mod multiple {
    use super::*;
    #[test]
    fn partial() {
        let h = Machine::new();
        let id = done(&h, &["one", "two"]);
        fs::remove_file(h.root.join("two").join(MARKER)).unwrap();
        let r = undo(&h, &id).unwrap();
        assert_eq!(r["removed"], json!(["one"]));
        assert_eq!(r["failed"][0]["name"], "two");
        assert_eq!(r["ok"], false)
    }
    #[test]
    fn all() {
        let h = Machine::new();
        let id = done(&h, &["one", "two"]);
        assert_eq!(undo(&h, &id).unwrap()["removed"], json!(["one", "two"]))
    }
    #[test]
    fn empty() {
        let h = Machine::new();
        let id = done(&h, &[]);
        assert_eq!(undo(&h, &id).unwrap()["ok"], true)
    }
    #[test]
    fn active() {
        let h = Machine::new();
        let id = done(&h, &["one"]);
        let mut q = h.input();
        q["request_key"] = Value::Null;
        h.post("profiles", q).unwrap();
        assert_eq!(undo(&h, &id), Err(409));
        assert!(h.root.join("one").exists())
    }
    #[test]
    fn retry_partial() {
        let h = Machine::new();
        let id = done(&h, &["one", "two"]);
        let path = h.root.join("one").join(MARKER);
        let marker = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        undo(&h, &id).unwrap();
        fs::write(&path, marker).unwrap();
        assert_eq!(undo(&h, &id).unwrap()["removed"], json!(["two", "one"]))
    }
}

mod restoring {
    use super::*;
    #[test]
    fn point() {
        let h = Machine::new();
        h.post("restore", h.input()).unwrap();
        let w = h.pop();
        w.undo_point(&h.root).unwrap();
        assert_eq!(
            h.journal.lookup(w.id()).unwrap().undo_archive.as_deref(),
            h.root.to_str()
        )
    }
    #[test]
    fn relative() {
        let h = Machine::new();
        h.post("restore", h.input()).unwrap();
        let w = h.pop();
        assert_eq!(w.undo_point(Path::new("other")), Err(409))
    }
    #[test]
    fn progress() {
        let h = Machine::new();
        h.post("restore", h.input()).unwrap();
        let w = h.pop();
        assert_eq!(w.progress(&Received::default()), Err(409))
    }
    #[test]
    fn abort() {
        let h = Machine::new();
        h.post("restore", h.input()).unwrap();
        let w = h.pop();
        let path = w.archive().to_owned();
        drop(w);
        assert!(!path.exists())
    }
    #[test]
    fn retain() {
        let h = Machine::new();
        h.post("restore", h.input()).unwrap();
        let w = h.pop();
        let path = w.archive().to_owned();
        w.finish(0).unwrap();
        assert!(path.exists())
    }
    #[test]
    fn kind() {
        let h = Machine::new();
        h.post("restore", h.input()).unwrap();
        let w = h.pop();
        assert_eq!(h.runs.status(w.id()), Err(404))
    }
}

#[derive(Default)]
struct Receiver {
    mode: u8,
    published: Vec<String>,
}
impl ReceiveHost for Receiver {
    type Stage = String;
    fn approve_new(&self, _: &str, name: &str) -> bool {
        self.mode != 1 && name != "declined"
    }
    fn inspect(&mut self, root: &str) -> Result<(Vec<Member>, u64), String> {
        if self.mode == 2 {
            return Err("read failed".into());
        }
        Ok((
            vec![Member {
                name: format!("{root}/model.txt"),
                size: 8,
                regular_or_directory: self.mode != 3,
            }],
            if self.mode == 4 { 1 } else { u64::MAX },
        ))
    }
    fn stage(&mut self, _: &str, name: &str, _: &[Member]) -> Result<String, String> {
        if self.mode == 5 {
            Err("stage".into())
        } else {
            Ok(name.into())
        }
    }
    fn settings(&self, _: &String) -> Result<(Value, Vec<String>, Vec<Value>), String> {
        if self.mode == 6 {
            return Err("settings".into());
        }
        Ok((
            json!({"gateway":{"multiplex":true},"platforms":{"chat":{"enabled":true}}}),
            vec!["chat".into()],
            vec![json!({"enabled":true}), json!({"state":"completed"})],
        ))
    }
    fn prepare(&self, _: &String, cfg: Value, jobs: Vec<Value>) -> Result<(), String> {
        assert_eq!(cfg["platforms"]["chat"]["enabled"], false);
        assert!(cfg["gateway"].get("multiplex").is_none());
        assert_eq!(jobs[0]["state"], "paused");
        assert_eq!(jobs[1]["state"], "completed");
        if self.mode == 7 {
            Err("write".into())
        } else {
            Ok(())
        }
    }
    fn token(&mut self) -> String {
        if self.mode == 8 {
            "bad".into()
        } else {
            "a".repeat(32)
        }
    }
    fn persist(&self, _: &Received) -> Result<(), String> {
        if self.mode == 9 {
            Err("journal".into())
        } else {
            Ok(())
        }
    }
    fn publish_new(&mut self, stage: String, name: &str, marker: &str) -> Result<Value, String> {
        assert_eq!(stage, name);
        assert!(marker.ends_with(&"a".repeat(32)));
        if self.mode == 10 {
            return Err("collision".into());
        }
        self.published.push(name.into());
        Ok(json!([1, 2]))
    }
}
const MANIFEST: &[u8] = br#"{"format":1,"profiles":[{"root":"default"}]}"#;

mod receiving {
    use super::*;
    #[test]
    fn declined() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 1,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn inspect() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 2,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn link() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 3,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn no_space() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 4,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn stage() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 5,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn settings() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 6,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn prepare() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 7,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn token() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 8,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn publish() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver {
            mode: 10,
            ..Default::default()
        };
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert!(receiver.published.is_empty());
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 0);
        assert_eq!(r["result"]["created"], json!([]));
        assert_eq!(r["result"]["failed"][0]["name"], "one")
    }
    #[test]
    fn invalid() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        assert_eq!(w.receive(&mut Receiver::default(), br#"broken"#), Err(400));
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 1);
        assert_eq!(r["line_count"], 1)
    }
    #[test]
    fn missing() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        assert_eq!(w.receive(&mut Receiver::default(), br#"{}"#), Err(400));
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 1);
        assert_eq!(r["line_count"], 1)
    }
    #[test]
    fn unsupported() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        assert_eq!(
            w.receive(&mut Receiver::default(), br#"{"format":2,"profiles":[]}"#),
            Err(400)
        );
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 1);
        assert_eq!(r["line_count"], 1)
    }
    #[test]
    fn no_profiles() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        assert_eq!(
            w.receive(&mut Receiver::default(), br#"{"format":1}"#),
            Err(400)
        );
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 1);
        assert_eq!(r["line_count"], 1)
    }
    #[test]
    fn duplicate() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        assert_eq!(
            w.receive(
                &mut Receiver::default(),
                br#"{"format":1,"profiles":[{"root":"a"},{"root":"a"}]}"#
            ),
            Err(400)
        );
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 1);
        assert_eq!(r["line_count"], 1)
    }
    #[test]
    fn bad_path() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        assert_eq!(
            w.receive(
                &mut Receiver::default(),
                br#"{"format":1,"profiles":[{"root":"../a"}]}"#
            ),
            Err(400)
        );
        let r = status(&h, &id);
        assert_eq!(r["exit_code"], 1);
        assert_eq!(r["line_count"], 1)
    }
    #[test]
    fn failure() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut r = Receiver {
            mode: 9,
            ..Default::default()
        };
        assert_eq!(w.receive(&mut r, MANIFEST), Err(400));
        assert_eq!(status(&h, &id)["exit_code"], 1);
        assert!(r.published.is_empty())
    }
    #[test]
    fn success() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        let mut receiver = Receiver::default();
        w.receive(&mut receiver, MANIFEST).unwrap();
        assert_eq!(receiver.published, ["one"]);
        let r = status(&h, &id);
        assert_eq!(r["result"]["created"][0]["identity"], json!([1, 2]));
        assert!(r["result"]["created"][0].get("pending").is_none())
    }
    #[test]
    fn bots() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        w.receive(&mut Receiver::default(), MANIFEST).unwrap();
        assert_eq!(
            status(&h, &id)["result"]["messaging_off"]["one"],
            json!(["chat"])
        )
    }
    #[test]
    fn jobs() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        w.receive(&mut Receiver::default(), MANIFEST).unwrap();
        assert_eq!(status(&h, &id)["result"]["routines_paused"]["one"], 1)
    }
    #[test]
    fn unknown_root() {
        let h = Machine::new();
        let w = begin(&h);
        let id = w.id().to_owned();
        w.receive(&mut Receiver::default(), br#"{"format":1,"profiles":[]}"#)
            .unwrap();
        assert_eq!(status(&h, &id)["result"]["failed"][0]["name"], "one")
    }
}
#[test]
fn keep_successes_around_failure() {
    let h = Machine::new();
    let mut q = h.input();
    q["profiles"] = json!([{"archive_root":"default","name":"one"},{"archive_root":"default","name":"declined"},{"archive_root":"default","name":"three"}]);
    h.post("profiles", q).unwrap();
    let w = h.pop();
    let id = w.id().to_owned();
    let mut r = Receiver::default();
    w.receive(&mut r, MANIFEST).unwrap();
    assert_eq!(r.published, ["one", "three"]);
    let v = status(&h, &id);
    assert_eq!(v["result"]["failed"][0]["name"], "declined");
    assert_eq!(v["result"]["created"].as_array().unwrap().len(), 2);
}
