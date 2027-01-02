#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/prompt_history.rs"]
pub mod support;
use fixture::{json, Value};
use support::*;

use client::{actor, link, rpc, AuthorityConnection, Handler};
fn denied(frame: Value) {
    assert_eq!(frame["error"]["code"], 4001, "{frame}");
    assert!(frame.get("result").is_none());
    assert!(!frame.to_string().contains("PRIVATE"));
}
#[test]
fn unmounted() {
    let mut v = setup();
    for (method, p) in [(LIST, json!({})), (ADD, json!({"text":"hello"}))] {
        let r = rpc(&mut link(), &mut v.app.host, method, p);
        assert_eq!(r["error"]["code"], -32601);
    }
}
#[test]
fn no_session() {
    let mut v = setup();
    let a = AuthorityConnection::new(
        "work",
        "inst",
        &json!({"user_id":"owner","capabilities":["session:read","session:submit"]}),
        false,
    )
    .unwrap();
    let h = v.mount();
    let r = h.prompt_history(&a, ADD, &json!({"text":"hi"})).unwrap();
    assert_eq!(r, json!({"ok":true,"remembered":true}));
    assert_eq!(
        h.prompt_history(&a, LIST, &json!({})).unwrap()["entries"],
        json!(["hi"])
    );
}
#[test]
fn grants() {
    let mut v = setup();
    for caps in [
        vec!["read"],
        vec!["submit"],
        vec!["read", "control"],
        vec![],
    ] {
        let a = actor(&caps);
        assert!(v.mount().prompt_history(&a, LIST, &json!({})).is_err());
        assert!(v
            .mount()
            .prompt_history(&a, ADD, &json!({"text":"hey"}))
            .is_err());
    }
    assert_eq!(v.owner.calls.get(), 0);
}
#[test]
fn operator_not_owner() {
    let mut v = setup();
    let a = AuthorityConnection::new("work", "inst", &json!({"user_id":"guest"}), true).unwrap();
    assert!(v.mount().prompt_history(&a, LIST, &json!({})).is_err());
}
#[test]
fn profile_owner() {
    let mut v = setup();
    v.seed("+PRIVATE\n");
    v.owner.scope.owner = "guest".into();
    denied(v.send(LIST, json!({})));
    denied(v.send(ADD, json!({"text":"test"})));
    assert_eq!(v.read(), "+PRIVATE\n");
}
#[test]
fn legacy_login() {
    let mut v = setup();
    v.owner.scope.owner = "basic:id".into();
    let a = AuthorityConnection::new(
        "work",
        "inst",
        &json!({"user_id":"auth:v1:[\"basic\",\"\",\"id\"]"}),
        false,
    )
    .unwrap();
    assert!(v.mount().prompt_history(&a, LIST, &json!({})).is_ok());
}
#[test]
fn foreign_issuer() {
    let mut v = setup();
    v.owner.scope.owner = "basic:id".into();
    let a = AuthorityConnection::new(
        "work",
        "inst",
        &json!({"user_id":"auth:v1:[\"basic\",\"else\",\"id\"]"}),
        false,
    )
    .unwrap();
    assert!(v.mount().prompt_history(&a, LIST, &json!({})).is_err());
}
#[test]
fn server_profile() {
    let mut v = setup();
    v.owner.scope.profile = "else".into();
    denied(v.send(LIST, json!({})));
    assert!(!v.file().exists());
}
#[test]
fn client_profile() {
    let mut v = setup();
    denied(v.send(LIST, json!({"profile":"other"})));
    denied(v.send(ADD, json!({"profile":"other","text":"PRIVATE"})));
    assert_eq!(v.owner.calls.get(), 0);
}
#[test]
fn explicit_profile() {
    let mut v = setup();
    let r = v.send(ADD, json!({"profile":"work","text":"hi"}));
    assert_eq!(r["result"]["remembered"], true);
    assert_eq!(
        v.send(LIST, json!({"profile":"work"}))["result"]["entries"],
        json!(["hi"])
    );
}
#[test]
fn draining() {
    let mut v = setup();
    let mut a = actor(&["read", "submit"]);
    a.draining = true;
    assert!(v
        .mount()
        .prompt_history(&a, ADD, &json!({"text":"no"}))
        .is_err());
    assert!(!v.file().exists());
}
#[test]
fn closed() {
    let mut v = setup();
    let mut a = actor(&["read", "submit"]);
    a.close();
    assert!(v.mount().prompt_history(&a, LIST, &json!({})).is_err());
    assert_eq!(v.owner.calls.get(), 0);
}
#[test]
fn malformed_add() {
    let mut v = setup();
    for p in [
        json!({}),
        json!({"text":1}),
        json!({"text":null}),
        json!({"text":[]}),
        json!({"text":"PRIVATE","path":"file"}),
        json!({"text":"PRIVATE","session_id":"no"}),
    ] {
        denied(v.send(ADD, p));
    }
    assert!(!v.file().exists());
}
#[test]
fn malformed_list() {
    let mut v = setup();
    for p in [
        json!({"text":"PRIVATE"}),
        json!({"session_id":"id"}),
        json!({"home":"foo"}),
        json!({"limit":10}),
    ] {
        denied(v.send(LIST, p));
    }
    assert_eq!(v.owner.calls.get(), 0);
}
#[test]
fn invalid_method() {
    let mut v = setup();
    assert!(v
        .mount()
        .prompt_history(&actor(&["read", "submit"]), "prompt.submit", &json!({}))
        .is_err());
    assert_eq!(v.owner.calls.get(), 0);
}
#[test]
fn read_only() {
    let mut v = setup();
    v.seed("+hello");
    v.owner.scope.writable = false;
    assert_eq!(v.list(), json!(["hello"]));
    denied(v.send(ADD, json!({"text":"PRIVATE"})));
    assert_eq!(v.read(), "+hello");
}
#[test]
fn host_denial() {
    let mut v = setup();
    v.owner.deny = true;
    denied(v.send(ADD, json!({"text":"PRIVATE"})));
    assert!(!v.file().exists());
}
#[test]
fn stale_before_open() {
    for check in [2, 3] {
        let mut v = setup();
        v.owner.revoke = check;
        denied(v.send(ADD, json!({"text":"PRIVATE"})));
        assert!(!v.file().exists());
    }
}
#[test]
fn stale_append() {
    let mut v = setup();
    v.seed("+prior");
    v.owner.revoke = 4;
    denied(v.send(ADD, json!({"text":"PRIVATE"})));
    assert_eq!(v.read(), "+prior");
}
#[test]
fn stale_list() {
    let mut v = setup();
    v.seed("+PRIVATE");
    v.owner.revoke = 3;
    denied(v.send(LIST, json!({})));
}
#[test]
fn relative_home() {
    let mut v = setup();
    v.owner.scope.home = "work".into();
    denied(v.send(LIST, json!({})));
}
#[test]
fn missing_home() {
    let mut v = setup();
    v.owner.scope.home = v.app.dir.join("missing");
    denied(v.send(ADD, json!({"text":"hi"})));
    assert!(!v.owner.scope.home.exists());
}
#[test]
fn separate_profiles() {
    let mut one = setup();
    let mut two = setup();
    assert!(one.add("first"));
    assert!(two.add("second"));
    assert_eq!(one.list(), json!(["first"]));
    assert_eq!(two.list(), json!(["second"]));
}
#[test]
fn extra_policy() {
    let mut v = setup();
    v.owner.reject = "PRIVATE".into();
    assert!(!v.add("text PRIVATE"));
    assert!(!v.file().exists());
    v.seed("+PRIVATE\n\n+ok");
    assert_eq!(v.list(), json!(["ok"]));
}
#[test]
fn blank() {
    let mut v = setup();
    for text in ["", " ", "\t\n", "　"] {
        assert!(!v.add(text));
    }
    assert!(!v.file().exists());
}
#[test]
fn control() {
    let mut v = setup();
    for text in ["a\0b", "a\rb", "\u{1b}[31mmessage", "a\u{7}b"] {
        assert!(!v.add(text));
    }
    assert!(!v.file().exists());
}
#[test]
fn credential_add() {
    let mut v = setup();
    for text in [
        "api_key=synthetic-value",
        "Authorization: Bearer demo-value-only",
        "https://example.invalid?client_secret=sample",
        "https://demo:example@example.invalid",
    ] {
        assert!(!v.add(text), "{text}");
    }
    assert!(!v.file().exists());
}
#[test]
fn credentials_in_file() {
    let mut v = setup();
    v.seed("# 0\n+ok\n# 1\n+Authorization: Bearer demo-value-only\n# 2\n+test\n+password: synthetic-value\n");
    assert_eq!(v.list(), json!(["ok"]));
}
#[test]
fn history_never_echoes_add() {
    let mut v = setup();
    let r = v.send(ADD, json!({"text":"PRIVATE"}));
    assert_eq!(r["result"], json!({"ok":true,"remembered":true}));
    assert!(!r.to_string().contains("PRIVATE"));
}
#[test]
fn authority_validation() {
    let a = actor(&["read", "submit"]);
    for method in [LIST, ADD] {
        let result = a.dispatch(
            &json!({"id":1,"method":method,"params":{"session_id":"x"}}),
            |_, _| panic!(),
        );
        denied(result);
    }
}
