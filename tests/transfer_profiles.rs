#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::hermes_cli::{
    dashboard_auth::body_limit::{declared, limit},
    profile_transfer_receive::Received,
    web_routers::transfer::*,
};
use serde_json::json;
use std::fs;
use temp::Temp;

mod selection {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(wanted(&json!([])), Err(400))
    }
    #[test]
    fn none() {
        assert_eq!(wanted(&json!(null)), Err(400))
    }
    #[test]
    fn scalar() {
        assert_eq!(wanted(&json!("a")), Err(400))
    }
    #[test]
    fn obj() {
        assert_eq!(wanted(&json!({})), Err(400))
    }
    #[test]
    fn invalid_member() {
        assert_eq!(wanted(&json!([1])), Err(400))
    }
    #[test]
    fn wrong() {
        assert_eq!(wanted(&json!([{}])), Err(400))
    }
    #[test]
    fn missing() {
        assert_eq!(wanted(&json!([{"name":"a"}])), Err(400))
    }
    #[test]
    fn no_name() {
        assert_eq!(wanted(&json!([{"archive_root":"a"}])), Err(400))
    }
    #[test]
    fn invalid_name() {
        assert_eq!(wanted(&json!([{"archive_root":"a","name":4}])), Err(400))
    }
    #[test]
    fn invalid_root() {
        assert_eq!(wanted(&json!([{"archive_root":true,"name":"b"}])), Err(400))
    }
    #[test]
    fn blank() {
        assert_eq!(wanted(&json!([{"archive_root":"","name":"ok"}])), Err(400))
    }
    #[test]
    fn space() {
        assert_eq!(wanted(&json!([{"archive_root":" ","name":"ok"}])), Err(400))
    }
    #[test]
    fn slash() {
        assert_eq!(
            wanted(&json!([{"archive_root":"x/y","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn backslash() {
        assert_eq!(
            wanted(&json!([{"archive_root":"x\\y","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn dot() {
        assert_eq!(wanted(&json!([{"archive_root":".","name":"ok"}])), Err(400))
    }
    #[test]
    fn parent() {
        assert_eq!(
            wanted(&json!([{"archive_root":"..","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn colon() {
        assert_eq!(
            wanted(&json!([{"archive_root":"a:b","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn upper() {
        assert_eq!(wanted(&json!([{"archive_root":"A","name":"ok"}])), Err(400))
    }
    #[test]
    fn hidden() {
        assert_eq!(
            wanted(&json!([{"archive_root":".x","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn unicode() {
        assert_eq!(
            wanted(&json!([{"archive_root":"日本","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn oversized() {
        assert_eq!(
            wanted(
                &json!([{"archive_root":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx","name":"ok"}])
            ),
            Err(400)
        )
    }
    #[test]
    fn leading() {
        assert_eq!(
            wanted(&json!([{"archive_root":"-x","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn under() {
        assert_eq!(
            wanted(&json!([{"archive_root":"_a","name":"ok"}])),
            Err(400)
        )
    }
    #[test]
    fn reserved() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"default"}])),
            Err(400)
        )
    }
    #[test]
    fn mixed() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"DeFauLt"}])),
            Err(400)
        )
    }
    #[test]
    fn shell() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"root"}])),
            Err(400)
        )
    }
    #[test]
    fn temp() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"tmp"}])),
            Err(400)
        )
    }
    #[test]
    fn test_name() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"test"}])),
            Err(400)
        )
    }
    #[test]
    fn admin() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"sudo"}])),
            Err(400)
        )
    }
    #[test]
    fn old() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"hermes"}])),
            Err(400)
        )
    }
    #[test]
    fn own() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"amateras"}])),
            Err(400)
        )
    }
    #[test]
    fn bad() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"a b"}])),
            Err(400)
        )
    }
    #[test]
    fn path() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"../a"}])),
            Err(400)
        )
    }
    #[test]
    fn empty_name() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":""}])),
            Err(400)
        )
    }
    #[test]
    fn too_long() {
        assert_eq!(
            wanted(
                &json!([{"archive_root":"default","name":"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"}])
            ),
            Err(400)
        )
    }
    #[test]
    fn leading_dot() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":".a"}])),
            Err(400)
        )
    }
    #[test]
    fn utf8() {
        assert_eq!(
            wanted(&json!([{"archive_root":"default","name":"東京"}])),
            Err(400)
        )
    }
    #[test]
    fn duplicate() {
        assert_eq!(
            wanted(&json!([{"archive_root":"a","name":"b"},{"archive_root":"c","name":"B"}])),
            Err(400)
        )
    }
    #[test]
    fn order() {
        let v = wanted(
            &json!([{"archive_root":"default","name":"New"},{"archive_root":"b","name":"Copy"}]),
        )
        .unwrap();
        assert_eq!(
            v,
            vec![
                ("default".into(), "new".into()),
                ("b".into(), "copy".into())
            ]
        )
    }
    #[test]
    fn max() {
        let s = "x".repeat(64);
        assert_eq!(
            wanted(&json!([{"archive_root":s,"name":s}])).unwrap(),
            vec![(s.clone(), s)]
        )
    }
    #[test]
    fn same_root() {
        assert_eq!(
            wanted(&json!([{"archive_root":"a","name":"one"},{"archive_root":"a","name":"two"}]))
                .unwrap()
                .len(),
            2
        )
    }
}

mod packing {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(pack_names(&json!([])), Err(400))
    }
    #[test]
    fn blank() {
        assert_eq!(pack_names(&json!([""])), Err(400))
    }
    #[test]
    fn null() {
        assert_eq!(pack_names(&json!(null)), Err(400))
    }
    #[test]
    fn single() {
        assert_eq!(pack_names(&json!("default")), Err(400))
    }
    #[test]
    fn wrong() {
        assert_eq!(pack_names(&json!([1])), Err(400))
    }
    #[test]
    fn mixed() {
        assert_eq!(pack_names(&json!(["default", 1])), Err(400))
    }
    #[test]
    fn bad() {
        assert_eq!(pack_names(&json!(["a/b"])), Err(400))
    }
    #[test]
    fn long() {
        assert_eq!(
            pack_names(&json!([
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            ])),
            Err(400)
        )
    }
    #[test]
    fn uppercase() {
        assert_eq!(pack_names(&json!(["Foo"])), Err(400))
    }
    #[test]
    fn unicode() {
        assert_eq!(pack_names(&json!(["東京"])), Err(400))
    }
    #[test]
    fn nested() {
        assert_eq!(pack_names(&json!([["foo"]])), Err(400))
    }
    #[test]
    fn trailing() {
        assert_eq!(pack_names(&json!(["one "])), Err(400))
    }
    #[test]
    fn first() {
        assert_eq!(pack_names(&json!(["default"])).unwrap(), ["default"])
    }
    #[test]
    fn duplicate() {
        assert_eq!(pack_names(&json!(["b", "a", "b"])).unwrap(), ["b", "a"])
    }
    #[test]
    fn dash() {
        assert_eq!(
            pack_names(&json!(["a-b", "x_1", "1"])).unwrap(),
            ["a-b", "x_1", "1"]
        )
    }
}

mod ids {
    use super::*;
    #[test]
    fn absent() {
        assert_eq!(request_id("a", &json!({})).unwrap().len(), 32)
    }
    #[test]
    fn new_id() {
        assert_ne!(request_id("a", &json!({})), request_id("a", &json!({})))
    }
    #[test]
    fn stable() {
        let v = json!({"request_key":"same"});
        assert_eq!(request_id("a", &v), request_id("a", &v))
    }
    #[test]
    fn scope() {
        let v = json!({"request_key":"same"});
        assert_ne!(request_id("a", &v), request_id("b", &v))
    }
    #[test]
    fn different() {
        assert_ne!(
            request_id("a", &json!({"request_key":"1"})),
            request_id("a", &json!({"request_key":"2"}))
        )
    }
    #[test]
    fn empty() {
        assert_eq!(request_id("a", &json!({"request_key":""})), Err(400))
    }
    #[test]
    fn nul() {
        assert_eq!(request_id("a", &json!({"request_key":"a\0b"})), Err(400))
    }
    #[test]
    fn max() {
        assert!(request_id("a", &json!({"request_key":"日".repeat(128)})).is_ok())
    }
    #[test]
    fn over() {
        assert_eq!(
            request_id("a", &json!({"request_key":"日".repeat(129)})),
            Err(400)
        )
    }
    #[test]
    fn non_string() {
        assert_eq!(
            request_id("a", &json!({"request_key":999})).unwrap().len(),
            32
        )
    }
}

mod names {
    use super::*;
    #[test]
    fn basic() {
        let t = Temp::new();
        assert_eq!(
            available_names(&t.0, "my-machine").unwrap()["host"],
            "my-machine"
        )
    }
    #[test]
    fn domain() {
        let t = Temp::new();
        assert_eq!(available_names(&t.0, "Host.local").unwrap()["host"], "host")
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        assert_eq!(available_names(&t.0, "").unwrap()["host"], "computer")
    }
    #[test]
    fn non_ascii() {
        let t = Temp::new();
        assert_eq!(available_names(&t.0, "東京").unwrap()["host"], "computer")
    }
    #[test]
    fn first() {
        let t = Temp::new();
        assert_eq!(available_names(&t.0, ".local").unwrap()["host"], "computer")
    }
    #[test]
    fn spaces() {
        let t = Temp::new();
        assert_eq!(
            available_names(&t.0, "Room  42").unwrap()["host"],
            "room-42"
        )
    }
    #[test]
    fn trim() {
        let t = Temp::new();
        assert_eq!(available_names(&t.0, "__abc--").unwrap()["host"], "abc")
    }
    #[test]
    fn special() {
        let t = Temp::new();
        assert_eq!(available_names(&t.0, "a_b").unwrap()["host"], "a_b")
    }
    #[test]
    fn max() {
        let t = Temp::new();
        assert_eq!(
            available_names(
                &t.0,
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            )
            .unwrap()["host"],
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        )
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        assert_eq!(
            available_names(&t.0.join("missing"), "host").unwrap()["names"],
            json!(["default"])
        )
    }
    #[test]
    fn sort() {
        let t = Temp::new();
        for name in ["z", "default", "a", ".hidden"] {
            fs::create_dir(t.0.join(name)).unwrap()
        }
        assert_eq!(
            available_names(&t.0, "host").unwrap()["names"],
            json!(["default", "a", "z"])
        )
    }
    #[test]
    fn file() {
        let t = Temp::new();
        fs::write(t.0.join("orphan"), b"").unwrap();
        assert_eq!(
            available_names(&t.0, "x").unwrap()["names"],
            json!(["default", "orphan"])
        )
    }
    #[test]
    fn broken() {
        let t = Temp::new();
        let path = t.0.join("file");
        fs::write(&path, b"x").unwrap();
        assert_eq!(available_names(&path, "x"), Err(503))
    }
}

mod limits {
    use super::*;
    #[test]
    fn chunk() {
        assert_eq!(
            limit("POST", "/api/ops/transfer/chunk", usize::MAX),
            BODY_MAX
        )
    }
    #[test]
    fn restore() {
        assert_eq!(
            limit("POST", "/api/ops/transfer/restore", usize::MAX),
            BODY_MAX
        )
    }
    #[test]
    fn pack() {
        assert_eq!(
            limit("POST", "/api/ops/transfer/pack", usize::MAX),
            BODY_MAX
        )
    }
    #[test]
    fn discard() {
        assert_eq!(
            limit("POST", "/api/ops/transfer/pack/discard", usize::MAX),
            BODY_MAX
        )
    }
    #[test]
    fn profiles() {
        assert_eq!(
            limit("POST", "/api/ops/transfer/profiles", usize::MAX),
            BODY_MAX
        )
    }
    #[test]
    fn undo() {
        assert_eq!(
            limit("POST", "/api/ops/transfer/profiles/undo", usize::MAX),
            BODY_MAX
        )
    }
    #[test]
    fn smaller() {
        assert_eq!(limit("POST", "/api/ops/transfer/chunk", 100), 100)
    }
    #[test]
    fn read() {
        assert_eq!(
            limit("GET", "/api/ops/transfer/profiles", usize::MAX),
            usize::MAX
        )
    }
    #[test]
    fn other() {
        assert_eq!(
            limit("POST", "/api/ops/transferred/chunk", usize::MAX),
            usize::MAX
        )
    }
    #[test]
    fn exact() {
        assert_eq!(
            declared(Some(&BODY_MAX.to_string()), BODY_MAX),
            Ok(Some(BODY_MAX))
        )
    }
    #[test]
    fn large() {
        assert_eq!(
            declared(Some(&(BODY_MAX + 1).to_string()), BODY_MAX),
            Err(413)
        )
    }
    #[test]
    fn invalid() {
        assert_eq!(declared(Some("-1"), BODY_MAX), Err(400))
    }
    #[test]
    fn flags() {
        assert_eq!(
            ImportPlan::Restore.flags(),
            [
                "--force",
                "--keep-host",
                "--messaging-off",
                "--routines-paused"
            ]
        )
    }
    #[test]
    fn no_flags() {
        assert!(ImportPlan::Profiles(vec![]).flags().is_empty())
    }
    #[test]
    fn empty_result() {
        assert_eq!(
            received_value(&Received::default()),
            json!({"created":[],"failed":[],"messaging_off":{},"routines_paused":{}})
        )
    }
    #[test]
    fn partial() {
        let mut r = Received::default();
        r.created.push(json!({"name":"a"}));
        r.failed.push(json!({"name":"b"}));
        r.messaging_off.insert("a".into(), vec!["chat".into()]);
        r.routines_paused.insert("a".into(), 2);
        let v = received_value(&r);
        assert_eq!(v["messaging_off"]["a"], json!(["chat"]));
        assert_eq!(v["routines_paused"]["a"], 2);
        assert_eq!(v["failed"][0]["name"], "b");
        assert_eq!(v["created"][0]["name"], "a")
    }
}
