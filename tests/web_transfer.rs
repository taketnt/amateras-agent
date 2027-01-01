#[path = "transfer/host.rs"]
mod support;
use amateras_agent::hermes_cli::web_routers::transfer::*;
use serde_json::{json, Value};
use std::fs;
use support::Machine;

mod malformed {
    use super::*;
    #[test]
    fn empty() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"", None), Err(400))
    }
    #[test]
    fn null() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"null", None), Err(400))
    }
    #[test]
    fn array() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"[]", None), Err(400))
    }
    #[test]
    fn int() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"1", None), Err(400))
    }
    #[test]
    fn bool() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"true", None), Err(400))
    }
    #[test]
    fn broken() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"{", None), Err(400))
    }
    #[test]
    fn garbage() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"not-json", None), Err(400))
    }
    #[test]
    fn object() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"{}", None), Err(400))
    }
    #[test]
    fn whitespace() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", b"  ", None), Err(400))
    }
    #[test]
    fn large() {
        let h = Machine::new();
        assert_eq!(
            h.raw(
                "POST",
                "transfer/chunk",
                &[],
                Some(&(BODY_MAX + 1).to_string())
            ),
            Err(413)
        )
    }
    #[test]
    fn streamed() {
        let h = Machine::new();
        assert_eq!(
            h.raw("POST", "transfer/chunk", &vec![0; BODY_MAX + 1], None),
            Err(413)
        )
    }
    #[test]
    fn invalid_length() {
        let h = Machine::new();
        assert_eq!(h.raw("POST", "transfer/chunk", &[], Some("-1")), Err(400))
    }
    #[test]
    fn missing() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"data":""})), Err(400))
    }
    #[test]
    fn negative() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":-1})), Err(400))
    }
    #[test]
    fn float() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":2.5})), Err(400))
    }
    #[test]
    fn boolean() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":true})), Err(400))
    }
    #[test]
    fn number_string() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":"0"})), Err(400))
    }
    #[test]
    fn nonzero() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":1})), Err(400))
    }
    #[test]
    fn encoding() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":0,"data":"?"})), Err(400))
    }
    #[test]
    fn array_data() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":0,"data":[]})), Err(400))
    }
    #[test]
    fn data_number() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":0,"data":123})), Err(400))
    }
    #[test]
    fn id_number() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":0,"upload_id":3})), Err(400))
    }
    #[test]
    fn profile() {
        let h = Machine::new();
        assert_eq!(
            h.post("chunk", json!({"offset":0,"profile":"default"})),
            Err(400)
        )
    }
    #[test]
    fn unknown() {
        let h = Machine::new();
        assert_eq!(
            h.post("chunk", json!({"offset":0,"upload_id":"bad"})),
            Err(404)
        )
    }
    #[test]
    fn no_config() {
        let h = Machine::new();
        h.configured.set(false);
        assert_eq!(h.post("chunk", json!({"offset":0})), Err(409))
    }
}

mod access {
    use super::*;
    #[test]
    fn chunk() {
        let h = Machine::new();
        h.writable.set(false);
        assert_eq!(h.post("chunk", json!({})), Err(403))
    }
    #[test]
    fn restore() {
        let h = Machine::new();
        h.writable.set(false);
        assert_eq!(h.post("restore", json!({})), Err(403))
    }
    #[test]
    fn pack() {
        let h = Machine::new();
        h.writable.set(false);
        assert_eq!(h.post("pack", json!({})), Err(403))
    }
    #[test]
    fn discard() {
        let h = Machine::new();
        h.writable.set(false);
        assert_eq!(h.post("pack/discard", json!({})), Err(403))
    }
    #[test]
    fn profiles() {
        let h = Machine::new();
        h.writable.set(false);
        assert_eq!(h.post("profiles", json!({})), Err(403))
    }
    #[test]
    fn undo() {
        let h = Machine::new();
        h.writable.set(false);
        assert_eq!(h.post("profiles/undo", json!({})), Err(403))
    }
    #[test]
    fn ambiguous_chunk() {
        let h = Machine::new();
        h.profiles.set(true);
        assert_eq!(h.post("chunk", json!({})), Err(400))
    }
    #[test]
    fn ambiguous_restore() {
        let h = Machine::new();
        h.profiles.set(true);
        assert_eq!(h.post("restore", json!({})), Err(400))
    }
    #[test]
    fn ambiguous_pack() {
        let h = Machine::new();
        h.profiles.set(true);
        assert_eq!(h.post("pack", json!({})), Err(400))
    }
    #[test]
    fn ambiguous_discard() {
        let h = Machine::new();
        h.profiles.set(true);
        assert_eq!(h.post("pack/discard", json!({})), Err(400))
    }
    #[test]
    fn ambiguous_profiles() {
        let h = Machine::new();
        h.profiles.set(true);
        assert_eq!(h.post("profiles", json!({})), Err(400))
    }
    #[test]
    fn ambiguous_undo() {
        let h = Machine::new();
        h.profiles.set(true);
        assert_eq!(h.post("profiles/undo", json!({})), Err(400))
    }
    #[test]
    fn unknown() {
        let h = Machine::new();
        assert_eq!(
            h.post("chunk?profile=missing", json!({"offset":0})),
            Err(404)
        )
    }
    #[test]
    fn explicit() {
        let h = Machine::new();
        h.profiles.set(true);
        assert!(h.post("chunk?profile=work", json!({"offset":0})).is_ok())
    }
    #[test]
    fn nonowner() {
        let h = Machine::new();
        h.owner.set(false);
        assert_eq!(h.get("transfer/profiles"), Err(403))
    }
    #[test]
    fn write_owner() {
        let h = Machine::new();
        h.owner.set(false);
        assert_eq!(h.post("chunk", json!({"offset":0})), Err(403))
    }
    #[test]
    fn machine_scope() {
        let h = Machine::new();
        h.scoped.set(true);
        assert_eq!(h.get("transfer/profiles"), Err(403))
    }
    #[test]
    fn limited_pack() {
        let h = Machine::new();
        h.scoped.set(true);
        assert_eq!(h.post("pack", json!({"profiles":["default"]})), Err(403))
    }
    #[test]
    fn limited_chunk() {
        let h = Machine::new();
        h.scoped.set(true);
        assert!(h.post("chunk?profile=default", json!({"offset":0})).is_ok())
    }
    #[test]
    fn limited_other() {
        let h = Machine::new();
        h.scoped.set(true);
        assert_eq!(h.post("chunk?profile=work", json!({"offset":0})), Err(403))
    }
    #[test]
    fn read_only() {
        let h = Machine::new();
        h.writable.set(false);
        assert_eq!(
            h.get("transfer/profiles").unwrap(),
            json!({"names":["default"],"host":"sample"})
        )
    }
    #[test]
    fn other_route() {
        let h = Machine::new();
        assert_eq!(h.get("checkpoints"), Err(403))
    }
}

mod chunks {
    use super::*;
    #[test]
    fn empty() {
        let h = Machine::new();
        assert_eq!(h.post("chunk", json!({"offset":0})).unwrap()["received"], 0)
    }
    #[test]
    fn null() {
        let h = Machine::new();
        assert_eq!(
            h.post("chunk", json!({"offset":0,"data":null})).unwrap()["received"],
            0
        )
    }
    #[test]
    fn append() {
        let h = Machine::new();
        let id = h.upload();
        let r = h
            .post("chunk", json!({"offset":3,"upload_id":id,"data":"ZA=="}))
            .unwrap();
        assert_eq!(r, json!({"upload_id":id,"received":4}))
    }
    #[test]
    fn different() {
        let h = Machine::new();
        let id = h.upload();
        assert_eq!(
            h.post("chunk", json!({"offset":0,"upload_id":id,"data":"ZA=="})),
            Err(409)
        )
    }
    #[test]
    fn gap() {
        let h = Machine::new();
        let id = h.upload();
        assert_eq!(
            h.post("chunk", json!({"offset":4,"upload_id":id})),
            Err(409)
        )
    }
    #[test]
    fn duplicate() {
        let h = Machine::new();
        let id = h.upload();
        assert_eq!(
            h.post("chunk", json!({"offset":0,"upload_id":id,"data":"YWJj"}))
                .unwrap()["received"],
            3
        )
    }
    #[test]
    fn missing() {
        let h = Machine::new();
        assert_eq!(h.get("backup/chunk"), Err(422))
    }
    #[test]
    fn negative() {
        let h = Machine::new();
        assert_eq!(h.get("backup/chunk?archive=s.zip&offset=-1"), Err(422))
    }
    #[test]
    fn zero() {
        let h = Machine::new();
        assert_eq!(h.get("backup/chunk?archive=s.zip&length=0"), Err(422))
    }
    #[test]
    fn long() {
        let h = Machine::new();
        assert_eq!(h.get("backup/chunk?archive=s.zip&length=8388609"), Err(422))
    }
    #[test]
    fn bad_number() {
        let h = Machine::new();
        assert_eq!(h.get("backup/chunk?archive=s.zip&offset=x"), Err(422))
    }
    #[test]
    fn absent() {
        let h = Machine::new();
        assert_eq!(h.get("backup/chunk?archive=absent.zip"), Err(404))
    }
    #[test]
    fn restricted() {
        let h = Machine::new();
        assert_eq!(h.get("backup/chunk?archive=imports.json"), Err(403))
    }
    #[test]
    fn read() {
        let h = Machine::new();
        fs::write(h._dir.0.join("backups/s.zip"), b"abc").unwrap();
        assert_eq!(
            h.get("backup/chunk?archive=s.zip").unwrap(),
            json!({"size":3,"offset":0,"data":"YWJj","done":true})
        )
    }
    #[test]
    fn range() {
        let h = Machine::new();
        fs::write(h._dir.0.join("backups/s.zip"), b"abc").unwrap();
        assert_eq!(
            h.get("backup/chunk?archive=s.zip&offset=1&length=1")
                .unwrap(),
            json!({"size":3,"offset":1,"data":"Yg==","done":false})
        )
    }
}

mod packing {
    use super::*;
    #[test]
    fn empty() {
        let h = Machine::new();
        h.packing.set(1);
        assert_eq!(h.post("pack", json!({"profiles":["default"]})), Err(400));
        assert_eq!(h._dir.0.join("backups").read_dir().unwrap().count(), 0)
    }
    #[test]
    fn error() {
        let h = Machine::new();
        h.packing.set(2);
        assert_eq!(h.post("pack", json!({"profiles":["default"]})), Err(503));
        assert_eq!(h._dir.0.join("backups").read_dir().unwrap().count(), 0)
    }
    #[test]
    fn partial() {
        let h = Machine::new();
        h.packing.set(3);
        assert_eq!(h.post("pack", json!({"profiles":["default"]})), Err(409));
        assert_eq!(h._dir.0.join("backups").read_dir().unwrap().count(), 0)
    }
    #[test]
    fn mismatch() {
        let h = Machine::new();
        h.packing.set(4);
        assert_eq!(h.post("pack", json!({"profiles":["default"]})), Err(409));
        assert_eq!(h._dir.0.join("backups").read_dir().unwrap().count(), 0)
    }
    #[test]
    fn names() {
        let h = Machine::new();
        let r = h.post("pack", json!({"profiles":["b","a","b"]})).unwrap();
        assert_eq!(
            r["profiles"],
            json!([{"name":"b","display_name":"B","sign_ins":["sample"]},{"name":"a","display_name":"A","sign_ins":["sample"]}])
        )
    }
    #[test]
    fn archive() {
        let h = Machine::new();
        let r = h.post("pack", json!({"profiles":["a"]})).unwrap();
        assert_eq!(r["size"], 3);
        let path = r["archive"].as_str().unwrap();
        assert_eq!(
            h.get(&format!("backup/chunk?archive={path}")).unwrap()["data"],
            "YWJj"
        );
        assert_eq!(
            h.post("pack/discard", json!({"archive":path})),
            Ok(json!({"ok":true}))
        );
        assert!(!std::path::Path::new(path).exists())
    }
    #[test]
    fn invalid() {
        let h = Machine::new();
        assert_eq!(h.post("pack", json!({"profiles":[]})), Err(400))
    }
    #[test]
    fn absent() {
        let h = Machine::new();
        assert_eq!(h.post("pack/discard", json!({})), Err(400))
    }
    #[test]
    fn normal() {
        let h = Machine::new();
        fs::write(h._dir.0.join("backups/a.zip"), b"x").unwrap();
        assert_eq!(h.post("pack/discard", json!({"archive":"a.zip"})), Err(403))
    }
    #[test]
    fn stale() {
        let h = Machine::new();
        let path = h._dir.0.join("backups/transfer-profiles-old.tar");
        let f = fs::File::create(&path).unwrap();
        f.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(f);
        h.post("pack", json!({"profiles":["a"]})).unwrap();
        assert!(!path.exists())
    }
    #[test]
    fn multiple() {
        let h = Machine::new();
        let req = json!({"profiles":["a"]});
        assert_ne!(
            h.post("pack", req.clone()).unwrap()["archive"],
            h.post("pack", req).unwrap()["archive"]
        )
    }
}

mod restore {
    use super::*;
    #[test]
    fn short() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["size"] = json!(2);
        assert_eq!(h.post("restore", body), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn large() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["size"] = json!(4);
        assert_eq!(h.post("restore", body), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn negative() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["size"] = json!(-1);
        assert_eq!(h.post("restore", body), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn bad() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["size"] = json!("3");
        assert_eq!(h.post("restore", body), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn none() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["size"] = json!(null);
        assert_eq!(h.post("restore", body), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn float() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["size"] = json!(3.5);
        assert_eq!(h.post("restore", body), Err(409));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn invalid() {
        let h = Machine::new();
        let req = h.input();
        h.zip.set(false);
        assert_eq!(h.post("restore", req), Err(400));
        assert!(h.journal.running().unwrap().is_none());
        assert!(h.workers.borrow().is_empty())
    }
    #[test]
    fn config() {
        let h = Machine::new();
        let req = h.input();
        h.configured.set(false);
        assert_eq!(h.post("restore", req), Err(409))
    }
    #[test]
    fn claimed() {
        let h = Machine::new();
        let req = h.input();
        let id = req["upload_id"].clone();
        h.post("restore", req).unwrap();
        assert_eq!(
            h.post("chunk", json!({"offset":3,"upload_id":id})),
            Err(404)
        )
    }
    #[test]
    fn plan() {
        let h = Machine::new();
        let req = h.input();
        let r = h.post("restore", req).unwrap();
        let w = h.pop();
        assert_eq!(w.plan(), &ImportPlan::Restore);
        assert_eq!(r["name"], "import");
        assert_eq!(r["keep_host"], true);
        assert_eq!(r["action_id"], w.id());
        assert_eq!(r["archive"], json!(w.archive()));
        assert_eq!(fs::read(w.archive()).unwrap(), b"abc")
    }
    #[test]
    fn queue() {
        let h = Machine::new();
        let req = h.input();
        h.accept.set(false);
        assert_eq!(h.post("restore", req), Err(503));
        assert!(h.journal.running().unwrap().is_none())
    }
    #[test]
    fn replay() {
        let h = Machine::new();
        let req = h.input();
        let r = h.post("restore", req.clone()).unwrap();
        let again = h.post("restore", req).unwrap();
        assert_eq!(again["replayed"], true);
        assert_eq!(again["action_id"], r["action_id"]);
        assert_eq!(h.workers.borrow().len(), 1);
    }
    #[test]
    fn completed() {
        let h = Machine::new();
        let req = h.input();
        h.post("restore", req.clone()).unwrap();
        h.pop().finish(0).unwrap();
        assert_eq!(h.post("restore", req).unwrap()["replayed"], true)
    }
    #[test]
    fn parallel() {
        let h = Machine::new();
        let req = h.input();
        h.post("restore", req.clone()).unwrap();
        let mut body = req;
        body["request_key"] = Value::Null;
        assert_eq!(h.post("restore", body), Err(409))
    }
    #[test]
    fn cross_kind() {
        let h = Machine::new();
        let req = h.input();
        h.post("restore", req.clone()).unwrap();
        assert_eq!(h.post("profiles", req), Err(409))
    }
    #[test]
    fn read_status() {
        let h = Machine::new();
        let req = h.input();
        let r = h.post("restore", req).unwrap();
        assert_eq!(
            h.get(&format!(
                "transfer/profiles/status?action_id={}",
                r["action_id"].as_str().unwrap()
            )),
            Err(404)
        )
    }
    #[test]
    fn unknown() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["upload_id"] = json!("a".repeat(24));
        assert_eq!(h.post("restore", body), Err(404))
    }
    #[test]
    fn bad_key() {
        let h = Machine::new();
        let req = h.input();
        let mut body = req;
        body["request_key"] = json!("");
        assert_eq!(h.post("restore", body), Err(400))
    }
}

mod admission_replay {
    use super::*;
    #[test]
    fn invalid() {
        let h = Machine::new();
        let q = h.input();
        h.zip.set(false);
        assert_eq!(h.post("restore", q.clone()), Err(400));
        h.zip.set(true);
        assert_eq!(h.post("restore", q), Err(400));
        assert!(h.workers.borrow().is_empty())
    }
    #[test]
    fn restore() {
        let h = Machine::new();
        let q = h.input();
        h.accept.set(false);
        assert_eq!(h.post("restore", q.clone()), Err(503));
        h.accept.set(true);
        assert_eq!(h.post("restore", q), Err(503))
    }
    #[test]
    fn profiles() {
        let h = Machine::new();
        let q = h.input();
        h.accept.set(false);
        assert_eq!(h.post("profiles", q.clone()), Err(503));
        h.accept.set(true);
        assert_eq!(h.post("profiles", q), Err(503))
    }
    #[test]
    fn prune() {
        let h = Machine::new();
        let q = h.input();
        h.post("restore", q).unwrap();
        let w = h.pop();
        let path = w.archive().to_owned();
        w.finish(0).unwrap();
        let f = fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(f);
        let mut next = h.input();
        next["request_key"] = json!("fresh");
        h.post("profiles", next).unwrap();
        assert!(!path.exists())
    }
    #[test]
    fn recent() {
        let h = Machine::new();
        let q = h.input();
        h.post("restore", q).unwrap();
        let w = h.pop();
        let path = w.archive().to_owned();
        w.finish(0).unwrap();
        let mut next = h.input();
        next["request_key"] = json!("fresh");
        h.post("profiles", next).unwrap();
        assert!(path.exists())
    }
    #[test]
    fn current() {
        let h = Machine::new();
        let q = h.input();
        let path = h
            ._dir
            .0
            .join("backups")
            .join(upload_name(q["upload_id"].as_str().unwrap()).unwrap());
        let f = fs::File::options().write(true).open(path).unwrap();
        f.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(f);
        h.post("restore", q).unwrap();
        assert!(h.pop().archive().exists())
    }
    #[test]
    fn unrelated() {
        let h = Machine::new();
        let q = h.input();
        let path = h._dir.0.join("backups/.claimed-unrelated.zip");
        let f = fs::File::create(&path).unwrap();
        f.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(f);
        h.post("profiles", q).unwrap();
        assert!(path.exists())
    }
}
