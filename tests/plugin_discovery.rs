use amateras_agent::tui_gateway::{
    methods_plugin_catalog::PublishedCatalog,
    methods_tools_plugin_servers::{Loaded, Registrations, Server, ServerIdentity},
};
use serde_json::{json, Value};

fn pin() -> Value {
    json!({"name":"slack","repo":"https://github.com/org/slack","subdir":"extensions/app",
        "sha":"A".repeat(40),"tier":"verified","private":"hidden","title":"Private title"})
}
#[test]
fn pin_projection_and_whitespace() {
    let c = PublishedCatalog::new(&[pin()], &[]);
    assert_eq!(
        c.lookup(" slack "),
        json!({"status":"found","entry":{"name":"slack",
        "repo":"https://github.com/org/slack","subdir":"extensions/app","sha":"a".repeat(40),"tier":"verified"}})
    );
    for name in [
        "",
        "../slack",
        "SLACK",
        "org/slack",
        "a b",
        "🧪",
        &"a".repeat(65),
    ] {
        assert_eq!(c.lookup(name), json!({"status":"invalid_name"}))
    }
    assert_eq!(c.lookup("line"), json!({"status":"unknown"}));
    let empty = PublishedCatalog::new(&[], &[]);
    assert_eq!(empty.lookup("slack")["status"], "unavailable");
    assert_eq!(empty.lookup(".")["status"], "invalid_name");
}
#[test]
fn reject_ambiguous_withdrawn_or_invalid_pin() {
    for removed in [
        json!({"name":"slack"}),
        json!({"repo":"git@github.com:ORG/slack.git"}),
        json!({"repo":"https://github.com/org/slack/"}),
    ] {
        assert_eq!(
            PublishedCatalog::new(&[pin()], &[removed]).lookup("slack"),
            json!({"status":"unknown"})
        )
    }
    for (key, value) in [
        ("sha", "main"),
        ("repo", "http://example.org"),
        ("subdir", ".."),
        ("tier", "private"),
        ("category", "unknown"),
    ] {
        let mut bad = pin();
        bad[key] = json!(value);
        for rows in [
            vec![bad.clone()],
            vec![bad.clone(), pin()],
            vec![pin(), bad],
        ] {
            assert_eq!(
                PublishedCatalog::new(&rows, &[]).lookup("slack"),
                json!({"status":"unknown"})
            )
        }
    }
}
fn identity() -> ServerIdentity {
    ServerIdentity {
        command: "agent".into(),
        args: vec!["start".into(), "app".into()],
        url: String::new(),
    }
}
fn manifest() -> Value {
    json!({"extensions":{"com.nousresearch.hermes":{"servers":{"z":{},"App":{}}}}})
}
fn runtime() -> Registrations {
    let mut r = Registrations::default();
    let server = Server {
        owner: "work".into(),
        declared: Some(identity()),
        native: Some(identity()),
        registered: ["live".into(), "duplicate".into()].into(),
        cached: ["cached".into(), "live".into()].into(),
        ..Default::default()
    };
    r.connections.insert("app".into(), "resolved".into());
    r.servers.insert("resolved".into(), server);
    r
}
#[test]
fn reserved_and_multiple_owners() {
    let mut r = runtime();
    for (key, names) in [
        ("work", vec!["native", "terminal", "live", ""]),
        ("other", vec!["duplicate", "skills_list", "own"]),
        ("third", vec!["duplicate"]),
    ] {
        r.loaded.insert(
            key.into(),
            Loaded {
                registered: names.into_iter().map(String::from).collect(),
                ..Default::default()
            },
        );
    }
    assert_eq!(
        json!(r.ownership()),
        json!({"work":["cached","live","native"],"other":["own"]})
    );
    r.servers.get_mut("resolved").unwrap().native = None;
    assert_eq!(
        json!(r.ownership()["work"]),
        json!(["cached", "live", "native"])
    );
}
fn exercise(mode: &str) {
    let mut r = runtime();
    let s = r.servers.get_mut("resolved").unwrap();
    s.status = Some(("missing_app".into(), "Install app".into()));
    let native = s.native.as_mut().unwrap();
    match mode {
        "command" => native.command = "other".into(),
        "args" => native.args.reverse(),
        "url" => native.url = "private".into(),
        "missing" => s.declared = None,
        "empty" => {
            native.command.clear();
            s.declared.as_mut().unwrap().command.clear();
        }
        "recycled" => s.recycled_stdio = true,
        "connected" => s.connected = true,
        "absent" => s.status = None,
        "malformed" => s.status = Some(("connected".into(), "private".into())),
        _ => s.status = Some((mode.into(), "Install app".into())),
    }
    let conflict = matches!(mode, "command" | "args" | "url" | "missing" | "empty");
    assert_eq!(r.ownership().is_empty(), conflict);
    let state = if conflict || matches!(mode, "absent" | "malformed") {
        "unknown"
    } else if matches!(mode, "recycled" | "connected") {
        "connected"
    } else {
        mode
    };
    let sentence = if matches!(state, "connected" | "unknown") {
        ""
    } else {
        "Install app"
    };
    assert_eq!(
        json!(r.rows("work", &manifest())),
        json!([
        {"name":"App","state":state,"sentence":sentence},{"name":"z","state":"unknown","sentence":""}])
    );
    assert_eq!(r.rows("other", &manifest())[0]["state"], "unknown");
    assert!(r.rows("work", &json!({})).is_empty());
}
macro_rules! cases {($($name:ident),*)=>{$(#[test]fn $name(){exercise(stringify!($name))})*}}
cases!(
    command,
    args,
    url,
    missing,
    empty,
    recycled,
    connected,
    absent,
    malformed,
    app_not_running,
    hermes_not_connected,
    endpoint_unavailable,
    no_interactive_session,
    version_too_old,
    missing_app,
    unsupported_gpu
);
