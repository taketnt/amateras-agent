use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_contract::AuthorityRefusal,
        session_controls::{AuthorityConnection, ControlResult},
    },
    tui_gateway::{
        contracts::{base::PROTOCOL, registry},
        event_replay::Replay,
        method_ctx::Handler,
        server_requests::Answer,
        session_transports::Transport,
        transport::Outbox,
    },
};
use serde_json::{json, Value};
fn grant() -> Grant {
    Grant {
        subject: "user".into(),
        profile_id: "default".into(),
        instance_id: "instance".into(),
        purpose: "interactive".into(),
        scope: "profile".into(),
        via: None,
        refuse_restart_wait: false,
        capabilities: ["read", "submit", "control", "approve", "respond", "create"]
            .into_iter()
            .map(|s| format!("session:{s}"))
            .collect(),
    }
}
fn transport() -> Transport {
    Transport::new(grant(), "epoch", 1, json!({"sources":[],"parameters":[]})).unwrap()
}
#[derive(Default)]
struct Host {
    calls: usize,
    queued: bool,
    answers: Vec<Answer>,
    revoked: bool,
}
impl Handler for Host {
    fn next_outgoing(
        &mut self,
        _: &AuthorityConnection,
    ) -> Option<amateras_agent::tui_gateway::method_ctx::Outgoing> {
        if self.calls == 0 || !std::mem::take(&mut self.queued) {
            return None;
        }
        Some(amateras_agent::tui_gateway::method_ctx::Outgoing::Event {
            session: "s".into(),
            sequence: 1,
            name: "message.delta".into(),
            payload: json!({"text":"stream"}),
        })
    }
    fn owns(&self, _: &AuthorityConnection, id: &str) -> bool {
        id == "s" && !self.revoked
    }
    fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
        true
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, _: &Value) -> ControlResult {
        self.calls += 1;
        match name {
            "session.resume" => Ok(
                json!({"session_id":"s","stored_session_id":"s","messages":[],"message_count":0,"running":false,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":format!("sub{}",self.calls),"revision":1,"execution_generation":0,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
            ),
            "projects.list" => Ok(json!({"untrusted":"hidden"})),
            _ => Err(AuthorityRefusal::new("unknown_method")),
        }
    }
    fn answer(&mut self, _: &AuthorityConnection, a: Answer) {
        self.answers.push(a)
    }
}
fn req(method: &str, p: Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"id":"r","params":p})
}
fn attached() -> (Transport, Host) {
    let mut link = transport();
    let mut host = Host::default();
    let r = link.dispatch(&mut host, &req("session.resume", json!({"session_id":"s"})));
    assert_eq!(r["result"]["session_id"], "s", "{r}");
    (link, host)
}
#[test]
fn malformed_messages_and_wrong_profiles_never_invoke_the_host() {
    let mut t = transport();
    let mut host = Host::default();
    assert_eq!(
        t.receive(&mut host, "{", 0).unwrap()["error"]["code"],
        -32700
    );
    for (request, code) in [
        (json!([]), -32600),
        (req("missing", json!({})), -32601),
        (req("session.resume", json!({"session_id":"other"})), 4001),
        (req("session.resume", json!({"profile":"other"})), 4001),
        (req("projects.list", json!({"extra":true})), 4001),
        (req("session.info", json!({"session_id":"s"})), 4001),
    ] {
        let result = t.dispatch(&mut host, &request);
        assert_eq!(result["error"]["code"], code, "{result}")
    }
    assert_eq!(host.calls, 0);
    let r = t.dispatch(&mut host, &req("projects.list", json!({})));
    assert_eq!(r["error"]["code"], -32603);
    assert!(!r.to_string().contains("hidden"));
    t.draining(true);
    assert!(t
        .dispatch(&mut host, &req("projects.list", json!({})))
        .get("error")
        .is_some());
    assert_eq!(host.calls, 1);
    t.close();
    assert!(t
        .dispatch(&mut host, &req("ping", json!({})))
        .get("error")
        .is_some())
}
#[test]
fn stale_detach_and_revoked_owner_cannot_steal_session() {
    let (mut t, mut h) = attached();
    let resume = req("session.resume", json!({"session_id":"s"}));
    t.dispatch(&mut h, &resume);
    let detach = |s: &str| {
        req(
            "session.detach",
            json!({"session_id":"s","subscription_id":s}),
        )
    };
    assert_eq!(
        t.dispatch(&mut h, &detach("sub1"))["result"]["detached"],
        false
    );
    let info = req("session.info", json!({"session_id":"s"}));
    assert_eq!(t.dispatch(&mut h, &info)["error"]["code"], -32601);
    assert_eq!(h.calls, 3);
    h.revoked = true;
    assert_eq!(t.dispatch(&mut h, &info)["error"]["code"], 4001);
    h.revoked = false;
    assert_eq!(
        t.dispatch(&mut h, &detach("sub2"))["result"]["detached"],
        true
    );
    assert_eq!(t.dispatch(&mut h, &info)["error"]["code"], 4001);
    assert_eq!(h.calls, 3)
}
#[test]
fn hello_replays_only_owned_events_and_does_not_authorize_writes() {
    let (mut t, mut h) = attached();
    t.publish(&h, "s", 1, "message.delta", &json!({"text":"日本語"}))
        .unwrap();
    let mut wrong = grant();
    wrong.subject = "other".into();
    assert!(t.reconnect(wrong).is_err());
    t.reconnect(grant()).unwrap();
    let r = t.dispatch(
        &mut h,
        &req(
            "client.hello",
            json!({"watermarks":{"s":0,"z":0},"session_epochs":{"s":"epoch"}}),
        ),
    );
    let pages = &r["result"]["per_session_replay"];
    assert_eq!(pages[0]["events"][0]["payload"]["text"], "日本語", "{r}");
    assert_eq!(pages[1]["error"], "permission_denied");
    assert!(t
        .publish(&h, "s", 2, "message.delta", &json!({"text":"blocked"}))
        .is_err());
}
#[test]
fn server_requests_are_typed_single_use_and_expire() {
    let (mut t, mut h) = attached();
    let p = json!({"session_id":"s","request_id":"a"});
    assert!(t.ask(&h, "s", "approval", &p, 1, 3).is_err());
    t.dispatch(
        &mut h,
        &req("client.capabilities", json!({"server_requests":true})),
    );
    let q = t.ask(&h, "s", "approval", &p, 1, 3).unwrap();
    let open = t.dispatch(
        &mut h,
        &req("session.events.since", json!({"session_id":"s"})),
    );
    assert_eq!(open["result"]["open_requests"][0]["id"], q["id"], "{open}");
    for choice in ["bad", "deny", "once"] {
        let msg = json!({"jsonrpc":"2.0","id":q["id"],"result":{"choice":choice}});
        assert!(t.receive(&mut h, &msg.to_string(), 2).is_none())
    }
    assert_eq!(h.answers.len(), 1);
    assert_eq!(h.answers[0].result.as_ref().unwrap()["choice"], "deny");
    t.ask(&h, "s", "approval", &p, 2, 2).unwrap();
    t.receive(&mut h, &req("ping", json!({})).to_string(), 4);
    assert!(h.answers[1].result.is_none())
}
#[test]
fn replay_honors_byte_limits_gaps_and_epoch_changes() {
    let mut r = Replay::new("e").unwrap();
    let v = r.record("s", 1, "m", &json!({})).unwrap();
    r.record("s", 2, "m", &json!({})).unwrap();
    let page = r.read_since("s", 0, None, Some(v.to_string().len() + 2));
    assert_eq!(page["more"], true);
    assert_eq!(page["last_sequence"], 1);
    assert!(r.record("s", 2, "m", &json!({})).is_err());
    r.record("s", 5, "m", &json!({})).unwrap();
    for (n, e) in [(2, None), (6, None), (4, Some("old"))] {
        assert_eq!(r.read_since("s", n, e, None)["snapshot_required"], true)
    }
    assert_eq!(r.read_since("s", 4, None, None)["count"], 1);
    let mut out = Outbox::new(5);
    assert!(out.enqueue(&json!("abc")));
    assert!(!out.enqueue(&json!(1)));
    assert!(out.closed());
    assert!(out.take().is_none())
}
#[test]
fn exported_contract_references_resolve() {
    let doc = registry::openrpc();
    let schemas = doc["components"]["schemas"].as_object().unwrap();
    assert_eq!(schemas.len(), 752);
    assert!(schemas.contains_key("CompletePathParams"));
    assert!(schemas.contains_key("CompletionItemsResult"));
    assert_eq!(
        schemas["ConnectorsListParams"]["properties"]["owner"]["discriminator"]["propertyName"],
        "type"
    );
    assert_eq!(
        schemas["GoalSnapshot"]["properties"]["wait_barrier"]["anyOf"][0]["discriminator"]
            ["mapping"]["pid"],
        "#/components/schemas/WaitBarrierTarget"
    );
    assert!(registry::v1("session.branch_stored")
        .unwrap()
        .check_input(&json!({"parent_session_id":""}))
        .is_err());
    assert!(registry::v1("connectors.list")
        .unwrap()
        .check_input(&json!({"owner":{"type":"session","session_id":""}}))
        .is_err());
    fn walk(doc: &Value, v: &Value) {
        if let Some(path) = v["$ref"].as_str() {
            assert!(doc.pointer(&path[1..]).is_some(), "{path}")
        }
        if let Some(o) = v.as_object() {
            for value in o.values() {
                walk(doc, value)
            }
        }
        if let Some(a) = v.as_array() {
            for value in a {
                walk(doc, value)
            }
        }
    }
    walk(&doc, &doc);
    assert!(schemas["ProjectInfo"]["properties"]
        .get("description")
        .is_some());
    assert!(schemas["ProjectTreeSession"]["properties"]
        .get("title")
        .is_some());
    assert!(registry::v1("projects.create")
        .unwrap()
        .check_input(&json!({"name":"x","description":true}))
        .is_err())
}

#[cfg(unix)]
#[test]
fn native_upgrade_requires_single_use_local_ticket() {
    use amateras_agent::gateway::{
        control_socket::PeerSubject, run_api::start_gateway_api, runtime_bootstrap::TicketStore,
    };
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt},
    };
    use tungstenite::{client::IntoClientRequest, connect, Message};
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tmp")
        .join(format!("rpc-{}", std::process::id()));
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let uid = root.metadata().unwrap().uid();
    let peer = PeerSubject::from_socket_credentials(&root.canonicalize().unwrap(), uid, uid, None)
        .unwrap();
    fs::remove_dir(&root).unwrap();
    let tickets = TicketStore::new("instance", ["default".into()].into()).unwrap();
    let token = tickets
        .mint(
            &peer,
            &json!({"purpose":"interactive","instance_id":"instance","profile_id":"default"}),
        )
        .unwrap();
    let api = start_gateway_api("127.0.0.1:0".parse().unwrap(), false)
        .ok()
        .unwrap();
    api.socket.set_nonblocking(false).unwrap();
    let addr = api.socket.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for i in 0..4 {
            let (stream, _) = api.socket.accept().unwrap();
            let accepted = api.accept_interactive(stream, &tickets);
            if i != 2 {
                assert!(accepted.is_err());
                continue;
            }
            let (socket, grant) = accepted.unwrap();
            let mut t = Transport::new(
                grant,
                "epoch",
                1,
                json!({"sources":["tui"],"parameters":[]}),
            )
            .unwrap();
            t.advertise(&["durable-admission-v1", "local-cli-create-v1"])
                .unwrap();
            socket
                .serve(
                    &mut t,
                    &mut Host {
                        queued: true,
                        ..Host::default()
                    },
                )
                .unwrap();
        }
    });
    for i in 0..4 {
        let suffix = if i == 0 { "?bad=1" } else { "" };
        let mut request = format!("ws://{addr}/api/ws{suffix}")
            .into_client_request()
            .unwrap();
        request.headers_mut().insert(
            "sec-websocket-protocol",
            format!("{PROTOCOL}, {token}").parse().unwrap(),
        );
        if i == 1 {
            request
                .headers_mut()
                .insert("origin", "http://localhost".parse().unwrap());
        }
        let result = connect(request);
        if i != 2 {
            assert!(result.is_err());
            continue;
        }
        let (mut ws, res) = result.unwrap();
        assert_eq!(res.headers()["sec-websocket-protocol"], PROTOCOL);
        let ready: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(ready["params"]["type"], "gateway.ready");
        registry::lookup(registry::Kind::Event, "gateway.ready")
            .unwrap()
            .check_input(&ready["params"]["payload"])
            .unwrap();
        ws.send(Message::text(req("ping", json!({})).to_string()))
            .unwrap();
        let pong: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(pong["result"]["pong"], true);
        ws.send(Message::text(
            req("runtime.describe", json!({})).to_string(),
        ))
        .unwrap();
        let desc: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        let runtime: amateras_agent::tui_gateway::contracts::canonical::RuntimeDescribe =
            serde_json::from_value(desc["result"].clone()).unwrap();
        assert!(runtime.supports_tui());
        ws.send(Message::text(
            req("session.resume", json!({"session_id":"s"})).to_string(),
        ))
        .unwrap();
        let resumed: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(resumed["result"]["session_id"], "s");
        let event: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(event["params"]["payload"]["text"], "stream");
        ws.close(None).unwrap()
    }
    server.join().unwrap();
}

#[test]
fn discovery_filters_commands_tools_and_scoped_sessions() {
    use amateras_agent::{
        tools::registry::{Names, Owner, ToolEntry, ToolRegistry},
        tui_gateway::{command_discovery::Catalog, methods_tools::Discovery},
    };
    let mut catalog =
        Catalog::builtin(|cmd| cmd == "new").with_terminal_commands(|cmd| cmd == "tools");
    assert!(!catalog.skill("RESET", "conflict", 1, "local"));
    assert!(catalog.add("view", "View", "Local", &["see"], &["show", "hide"]));
    assert!(catalog.skill("review", "Review", 4, "local"));
    let mut registry = ToolRegistry::default();
    for (name, group) in [("allowed", "read"), ("blocked", "read"), ("other", "write")] {
        registry
            .register(
                Some("s"),
                ToolEntry::new(
                    name,
                    group,
                    json!({"description":"Short. Extra text","parameters":{"type":"object"}}),
                    Owner::Builtin,
                    |_| panic!("discovery executed a tool"),
                ),
                false,
            )
            .unwrap()
    }
    let visible = Names::from(["allowed".into(), "other".into()]);
    let enabled = Names::from(["read".into()]);
    let mut h = Discovery::new(
        "user",
        "default",
        Some("s"),
        &catalog,
        &registry,
        &visible,
        &enabled,
    );
    let mut t = transport();
    let mut rpc = |name: &str, p: Value| {
        let v = t.dispatch(&mut h, &req(name, p));
        assert!(v.get("result").is_some(), "{name} {v}");
        v["result"].clone()
    };
    assert_eq!(
        rpc("command.resolve", json!({"name":"Reset"}))["canonical"],
        "new"
    );
    assert_eq!(rpc("commands.catalog", json!({}))["skill_count"], 1);
    assert_eq!(
        rpc("complete.slash", json!({"text":"/see sh"}))["items"][0]["text"],
        "show"
    );
    assert_eq!(
        rpc("complete.slash", json!({"text":"/res"}))["items"][0]["text"],
        "reset"
    );
    let result = rpc(
        "complete.slash",
        json!({"session_id":"s","text":"/tools disable "}),
    );
    assert_eq!(result["items"][0]["text"], "read");
    assert_eq!(result["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        rpc(
            "complete.slash",
            json!({"session_id":"s","text":"/tools enable "})
        )["items"][0]["text"],
        "write"
    );
    assert_eq!(
        rpc("complete.slash", json!({"text":"/tools disable read "}))["items"],
        json!([])
    );
    assert_eq!(
        rpc("tools.list", json!({"session_id":"s"}))["toolsets"][0]["tools"],
        json!(["allowed"])
    );
    assert!(rpc("toolsets.list", json!({}))["toolsets"][0]
        .get("tools")
        .is_none());
    let show = rpc("tools.show", json!({}));
    assert_eq!(show["total"], 1);
    assert_eq!(show["sections"][0]["tools"][0]["description"], "Short.");
    assert_eq!(
        t.dispatch(&mut h, &req("tools.list", json!({"session_id":"other"})))["error"]["code"],
        4001
    )
}

struct CompletionRoot(std::path::PathBuf);
impl CompletionRoot {
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "complete-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn file(&self, path: &str) {
        let full = self.0.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, "").unwrap();
    }
    fn query(&self, terminal: Value, p: Value) -> Value {
        use amateras_agent::{
            tools::registry::{Names, ToolRegistry},
            tui_gateway::{command_discovery::Catalog, methods_tools::Discovery},
        };
        let registry = ToolRegistry::default();
        let visible = Names::default();
        let catalog = Catalog::default();
        let mut h = Discovery::new(
            "user",
            "default",
            Some("s"),
            &catalog,
            &registry,
            &visible,
            &visible,
        )
        .with_workspace(&self.0, &terminal);
        transport().dispatch(&mut h, &req("complete.path", p))
    }
    fn items(&self, word: &str) -> Value {
        let reply = self.query(
            json!({}),
            json!({"session_id":"s","word":word,"cwd":"/wrong"}),
        );
        assert!(reply["result"]["items"].is_array(), "{reply}");
        reply["result"]["items"].clone()
    }
}
impl Drop for CompletionRoot {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap()
    }
}
#[test]
fn path_rpc_directives_and_plain_listing() {
    let root = CompletionRoot::new();
    root.file("src/日本語.rs");
    root.file("start.txt");
    root.file(".hidden");
    assert_eq!(root.items("@").as_array().unwrap().len(), 6);
    assert_eq!(root.items(""), json!([]));
    assert_eq!(
        root.items("./S"),
        json!([
        {"text":"./src/","display":"src/","meta":"dir"},
        {"text":"./start.txt","display":"start.txt","meta":""}])
    );
    assert_eq!(root.items("@s")[0]["text"], "@folder:src/");
    assert_eq!(root.items("@folder")[0]["text"], "@folder:src/");
    assert_eq!(
        root.items("@file:s"),
        json!([{"text":"@file:start.txt","display":"start.txt","meta":""}])
    );
    assert_eq!(root.items("@file:src/日")[0]["text"], "@file:src/日本語.rs");
    assert_eq!(root.items("@/src/")[0]["text"], "@file:src/日本語.rs");
    assert_eq!(root.items("@url:x"), json!([]));
}
#[test]
fn path_rpc_ownership_and_input() {
    let root = CompletionRoot::new();
    root.file("source.txt");
    for p in [
        json!({"session_id":"other","word":"s"}),
        json!({"session_id":"s","profile":"other","word":"s"}),
        json!({"session_id":"s","word":12}),
        json!({"session_id":"s","word":"s","extra":"x"}),
    ] {
        let v = root.query(json!({}), p);
        assert!(v.get("error").is_some(), "{v}");
    }
    assert_eq!(
        root.query(json!({}), json!({"word":"s"}))["result"]["items"],
        json!([])
    );
}
#[test]
fn path_rpc_frozen_terminal_policy() {
    let root = CompletionRoot::new();
    root.file("secret");
    let p = json!({"word":"s","session_id":"s"});
    for backend in [json!("ssh"), json!("docker"), json!("modal"), json!(true)] {
        assert_eq!(
            root.query(json!({"TERMINAL_ENV":backend}), p.clone())["result"]["items"],
            json!([])
        );
    }
    let mounted = json!({"TERMINAL_ENV":"docker","TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE":"yes"});
    assert_eq!(
        root.query(mounted, p)["result"]["items"][0]["text"],
        "secret"
    );
}
#[test]
fn path_search_rank_and_folders() {
    let root = CompletionRoot::new();
    for file in [
        "src/appChrome.rs",
        "chrome",
        "ChromeTabs",
        "xchrome.rs",
        "x_c_h_r_o_m_e",
        "deps/Chrome/other",
    ] {
        root.file(file)
    }
    let rows = root.items("@chrome");
    let names: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "@folder:deps/Chrome/",
            "@file:chrome",
            "@file:ChromeTabs",
            "@file:src/appChrome.rs",
            "@file:xchrome.rs",
            "@file:x_c_h_r_o_m_e"
        ]
    );
    assert_eq!(rows[3]["meta"], "src");
    assert_eq!(root.items("@folder:ch"), json!([]));
}
#[test]
fn path_search_excludes_hidden_and_generated() {
    let root = CompletionRoot::new();
    for name in [
        ".hidden/file.txt",
        "node_modules/file.txt",
        "target/file.txt",
        "build/file.txt",
        ".file.txt",
        "real/file.txt",
    ] {
        root.file(name)
    }
    assert_eq!(
        root.items("@file:fi"),
        json!([{"text":"@file:real/file.txt","display":"file.txt","meta":"real"}])
    );
    assert_eq!(root.items("@.fi")[0]["text"], "@file:.file.txt");
    assert_eq!(root.items("@folder:").as_array().unwrap().len(), 2);
}
#[test]
fn path_search_limit() {
    let root = CompletionRoot::new();
    for n in 0..40 {
        root.file(&format!("item{n:02}"))
    }
    for query in ["i", "@it"] {
        let v = root.items(query);
        assert_eq!(v.as_array().unwrap().len(), 30);
        assert_eq!(v[29]["display"], "item29");
    }
}
#[test]
fn path_search_stays_below_workspace() {
    let root = CompletionRoot::new();
    let other = CompletionRoot::new();
    other.file("outside.txt");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other.0, root.0.join("link")).unwrap();
    for word in [
        "../",
        "@file:../",
        "./link/",
        "@outside",
        "@link/",
        "/",
        "~/",
        "@//",
        "@file:./../",
    ] {
        assert_eq!(root.items(word), json!([]), "{word}");
    }
}

mod slash_menu {
    use super::*;
    use amateras_agent::tui_gateway::{command_discovery::Catalog, methods_complete::slash};
    fn menu() -> Catalog {
        Catalog::builtin(|s| {
            matches!(
                s,
                "save" | "verbose" | "model" | "new" | "context" | "reasoning" | "reload"
            )
        })
        .with_terminal_commands(|s| s == "cron")
    }
    #[test]
    fn replacement() {
        let c = menu();
        for (input, expected) in [
            ("/res", "/reset"),
            ("/new", "/new "),
            ("/model", "/model"),
            ("/ctx a", "/ctx all"),
            ("/cron   cr", "/cron   create"),
        ] {
            let v = slash(&c, input);
            let prefix: String = input
                .chars()
                .take(v["replace_from"].as_u64().unwrap() as usize)
                .collect();
            let item = &v["items"][0];
            assert_eq!(item["kind"], "command", "{v}");
            assert_eq!(
                format!("{prefix}{}", item["text"].as_str().unwrap()),
                expected
            );
        }
        assert_eq!(slash(&c, "text /new"), json!({"items":[]}));
    }
    #[test]
    fn visible_arguments() {
        let c = menu();
        assert_eq!(c.describe()["sub"]["/save"], json!(["json", "md", "html"]));
        assert_eq!(c.describe()["sub"]["/cron"].as_array().unwrap().len(), 8);
        assert_eq!(slash(&c, "/cron r")["items"].as_array().unwrap().len(), 3);
        assert_eq!(slash(&c, "/reload sk")["items"][0]["text"], "skills");
        assert_eq!(slash(&c, "/reasoning x")["items"][0]["text"], "xhigh");
        for text in [
            "/save json ",
            "/logs",
            "/tools ",
            "/cron list",
            "/cron add t",
            "/unknown ",
            "/verbose\u{3000}details",
        ] {
            assert_eq!(slash(&c, text)["items"], json!([]), "{text}");
        }
    }
    #[test]
    fn verbose_modes() {
        let c = menu();
        let bare = slash(&c, "/verbose details");
        assert_eq!(bare["replace_from"], 16);
        assert_eq!(bare["items"][0]["text"], " hidden");
        assert_eq!(
            slash(&c, "/verbose de")["items"].as_array().unwrap().len(),
            2
        );
        assert_eq!(
            slash(&c, "/verbose details t")["items"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let modes = slash(&c, "/verbose details tools re");
        assert_eq!(modes["items"][0]["text"], "reset");
        assert_eq!(modes["items"][0]["meta"], "clear tools override");
        assert_eq!(modes["replace_from"], 23);
        for text in [
            "/verbose details cycle ",
            "/verbose details no ",
            "/verbose details tools reset ",
        ] {
            assert_eq!(slash(&c, text)["items"], json!([]));
        }
        assert_eq!(
            slash(&Catalog::default(), "/verbose details")["items"],
            json!([])
        );
    }
    #[test]
    fn unicode_offsets() {
        let mut c = Catalog::default();
        assert!(c.add("設定", "options", "local", &[], &["変更"]));
        let v = slash(&c, "/設定 変");
        assert_eq!(v["replace_from"], 4);
        assert_eq!(v["items"][0]["text"], "変更");
    }
}
mod slash_search {
    use super::*;
    use amateras_agent::tui_gateway::{command_discovery::Catalog, methods_complete::slash};
    #[test]
    fn ranks_names_before_descriptions() {
        let mut c = Catalog::default();
        for (name, desc) in [
            ("one", "edit"),
            ("credit", "other"),
            ("editor", "other"),
            ("edit", "tool"),
            ("two", "editors"),
        ] {
            assert!(c.add(name, desc, "plugin", &[], &[]));
        }
        let r = slash(&c, "/EDIT");
        let rows: Vec<_> = r["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["display"].as_str().unwrap())
            .collect();
        assert_eq!(rows, ["/edit", "/editor", "/credit", "/one", "/two"]);
    }
    #[test]
    fn separate_limits_and_usage() {
        let mut c = Catalog::default();
        for n in 0..44 {
            c.add(&format!("task{n}"), "run", "Plugin", &[], &[]);
            c.skill(&format!("task-skill{n}"), "plan", n, "local");
        }
        let v = slash(&c, "/task");
        let rows = v["items"].as_array().unwrap();
        assert_eq!(rows.len(), 60);
        assert!(rows[..30].iter().all(|v| v["kind"] == "command"));
        assert!(rows[30..].iter().all(|v| v["kind"] == "skill"));
        assert_eq!(rows[30]["text"], "task-skill43");
    }
    #[test]
    fn bundled_visibility_and_search() {
        let mut c = Catalog::default();
        c.skill("notes", "record", 0, "bundled");
        c.skill("note", "write", 0, "local");
        c.skill("notebook", "read", 7, "bundled");
        let v = slash(&c, "/");
        assert_eq!(v["items"].as_array().unwrap().len(), 2);
        assert_eq!(v["items"][0]["text"], "notebook");
        assert_eq!(slash(&c, "/note")["items"][0]["text"], "note ");
        assert_eq!(slash(&c, "/record")["items"][0]["text"], "notes");
    }
    #[test]
    fn stacked_skills() {
        let mut c = Catalog::builtin(|name| name == "new");
        for skill in ["one", "two", "three", "four", "five", "six"] {
            c.skill(skill, "skill", 1, "local");
        }
        let v = slash(&c, "/one /two /th");
        assert_eq!(v["replace_from"], 10);
        assert_eq!(v["items"][0]["text"], "/three");
        assert_eq!(v["items"][0]["kind"], "skill");
        for text in [
            "/one /one /",
            "/one /new /",
            "/one /two /three /four /five /",
            "/one text /",
            "/one /on",
            "/one ",
        ] {
            assert_eq!(slash(&c, text)["items"], json!([]), "{text}");
        }
    }
}

mod composer_socket {
    use super::*;
    use amateras_agent::{
        tools::registry::{Names, ToolRegistry},
        tui_gateway::{command_discovery::Catalog, methods_tools::Discovery},
    };
    use amateras_terminal::gateway_client::{Failure, GatewayClient, Socket};
    use tungstenite::Message;
    #[test]
    fn negotiated_completions() {
        let root = CompletionRoot::new();
        root.file("src/日本語.txt");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let peer = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let mut link = Transport::new(
                grant(),
                "epoch",
                1,
                json!({"sources":["tui"],"parameters":[]}),
            )
            .unwrap();
            link.advertise(&["durable-admission-v1", "local-cli-create-v1"])
                .unwrap();
            let mut catalog = Catalog::builtin(|name| name == "new")
                .with_terminal_commands(|name| name == "cron");
            catalog.skill("review", "Review", 2, "local");
            let registry = ToolRegistry::default();
            let visible = Names::default();
            let mut host = Discovery::new(
                "user",
                "default",
                Some("s"),
                &catalog,
                &registry,
                &visible,
                &visible,
            )
            .with_workspace(&root.0, &json!({}));
            ws.send(Message::text(link.ready().to_string())).unwrap();
            for method in [
                "runtime.describe",
                "complete.slash",
                "complete.path",
                "complete.slash",
                "complete.path",
            ] {
                let raw = ws.read().unwrap();
                let request: Value = serde_json::from_str(raw.to_text().unwrap()).unwrap();
                assert_eq!(request["method"], method);
                assert!(request["params"].get("cwd").is_none());
                let reply = link.dispatch(&mut host, &request);
                ws.send(Message::text(reply.to_string())).unwrap();
            }
        });
        let mut client = GatewayClient::new(Socket::explicit(&url).unwrap());
        assert_eq!(client.complete_path("s", "./"), Err(Failure::NotSent));
        assert_eq!(client.complete_slash("s", "/"), Err(Failure::NotSent));
        client.negotiate().unwrap();
        let slash = client.complete_slash("s", "/cron cr").unwrap();
        assert_eq!(slash.items[0].text, "create");
        assert_eq!(slash.replace_from, Some(6));
        let paths = client.complete_path("s", "@file:src/日").unwrap();
        assert_eq!(paths.items[0].text, "@file:src/日本語.txt");
        assert_eq!(paths.items[0].kind, None);
        let skills = client.complete_slash("s", "/rev").unwrap();
        assert_eq!(skills.items[0].kind.as_deref(), Some("skill"));
        assert_eq!(skills.replace_from, Some(1));
        assert!(client.complete_path("other", "./").is_err());
        peer.join().unwrap();
    }
}
mod composer_wire {
    use super::*;
    use amateras_terminal::gateway_client::{Failure, GatewayClient, Transport as ClientTransport};
    #[derive(Default)]
    struct Wire {
        calls: Vec<Value>,
        response: Value,
    }
    impl ClientTransport for Wire {
        fn authorize(&self, _: &str, _: &Value) -> bool {
            true
        }
        fn request_id(&mut self) -> String {
            unreachable!()
        }
        fn exchange(
            &mut self,
            req: &Value,
            timeout: u64,
            receive: &mut dyn FnMut(&[u8]) -> Result<bool, Failure>,
        ) -> Result<(), Failure> {
            assert_eq!(timeout, 3);
            self.calls.push(req.clone());
            let answer = json!({"id":req["id"],"result":self.response});
            assert!(receive(answer.to_string().as_bytes())?);
            Ok(())
        }
    }
    #[test]
    fn empty_or_invalid_draft_not_sent() {
        let mut client = GatewayClient::new(Wire::default());
        for text in ["", "message /edit", "/x\nnext", "/edit\t"] {
            assert_eq!(client.complete_slash("s", text), Err(Failure::NotSent));
        }
        for word in ["", "a\r", "a\0b", &"x".repeat(4097)] {
            assert_eq!(client.complete_path("s", word), Err(Failure::NotSent));
        }
        assert_eq!(client.complete_path(" ", "."), Err(Failure::NotSent));
        assert!(client.transport.calls.is_empty());
    }
    #[test]
    fn reject_unusable_rows_without_retry() {
        let mut client = GatewayClient::new(Wire::default());
        for (idx, v) in [
            json!({"items":[{}]}),
            json!({"items":[{"text":"ok","meta":"\u{1b}[2J"}]}),
            json!({"items":[{"text":"x\n"}]}),
            json!({"items":[{"text":""}]}),
            json!({"replace_from":-1}),
            json!({"replace_from":3}),
        ]
        .into_iter()
        .enumerate()
        {
            client.transport.response = v;
            assert!(client.complete_slash("s", "/日").is_err());
            assert_eq!(client.transport.calls.len(), idx + 1);
        }
    }
    #[test]
    fn defaults_and_legacy_rows() {
        let mut client = GatewayClient::new(Wire::default());
        client.transport.response = json!({"items":[{"text":"example"}],"replace_from":null});
        let v = client.complete_slash("s", "/ex").unwrap();
        assert_eq!(v.replace_from, None);
        assert_eq!(v.items[0].display, "");
        assert!(v.items[0].kind.is_none());
        assert_eq!(
            client.transport.calls[0]["params"],
            json!({"session_id":"s","text":"/ex"})
        );
        client.transport.response = json!({});
        assert!(client.complete_path("s", "@").unwrap().items.is_empty());
        assert_eq!(
            client.transport.calls[1]["params"],
            json!({"session_id":"s","word":"@"})
        );
    }
}

mod completion_mount {
    use super::*;
    use amateras_agent::{
        gateway::session_policy::build_policy,
        tools::registry::{Names, ToolRegistry},
        tui_gateway::{
            command_discovery::Catalog, method_ctx::WithDiscovery, methods_tools::Discovery,
        },
    };
    #[derive(Default)]
    struct Scope {
        catalog: Catalog,
        registry: ToolRegistry,
        names: Names,
    }
    impl Scope {
        fn discovery(&self) -> Discovery<'_> {
            Discovery::new(
                "user",
                "default",
                Some("s"),
                &self.catalog,
                &self.registry,
                &self.names,
                &self.names,
            )
        }
    }
    #[test]
    fn session_and_completion_share_connection() {
        let root = CompletionRoot::new();
        root.file("src/lib.rs");
        let policy = build_policy(
            &json!({"source":"tui"}),
            &json!({}),
            &root.0,
            &json!({}),
            |_, _, _| Ok(vec![]),
        )
        .unwrap();
        let mut scope = Scope::default();
        scope.catalog.skill("review", "Review", 1, "local");
        let mut host = Host {
            queued: true,
            ..Host::default()
        };
        let mut mount = WithDiscovery::new(
            &mut host,
            scope.discovery().with_session_policy("s", &policy),
        );
        let mut t = transport();
        let resumed = t.dispatch(
            &mut mount,
            &req("session.resume", json!({"session_id":"s"})),
        );
        assert_eq!(resumed["result"]["session_id"], "s");
        let path = t.dispatch(
            &mut mount,
            &req(
                "complete.path",
                json!({"session_id":"s","word":"@lib","cwd":"/wrong"}),
            ),
        );
        assert_eq!(
            path["result"]["items"][0]["text"], "@file:src/lib.rs",
            "{path}"
        );
        let slash = t.dispatch(
            &mut mount,
            &req("complete.slash", json!({"session_id":"s","text":"/rev"})),
        );
        assert_eq!(slash["result"]["items"][0]["kind"], "skill");
        let outgoing = t.poll(&mut mount, 1).unwrap().unwrap();
        assert_eq!(outgoing["params"]["payload"]["text"], "stream");
        assert_eq!(host.calls, 1);
    }
    #[test]
    fn prompt_answer_reaches_session_owner() {
        let scope = Scope::default();
        let (mut t, mut h) = attached();
        let mut mount = WithDiscovery::new(&mut h, scope.discovery());
        t.dispatch(
            &mut mount,
            &req("client.capabilities", json!({"server_requests":true})),
        );
        let q = t
            .ask(
                &mount,
                "s",
                "approval",
                &json!({"session_id":"s","request_id":"a"}),
                1,
                3,
            )
            .unwrap();
        let reply = json!({"jsonrpc":"2.0","id":q["id"],"result":{"choice":"deny"}});
        assert!(t.receive(&mut mount, &reply.to_string(), 2).is_none());
        assert_eq!(h.answers.len(), 1);
        assert_eq!(h.answers[0].result.as_ref().unwrap()["choice"], "deny");
    }
    #[test]
    fn no_fallback_after_revocation() {
        let mut scope = Scope::default();
        scope.catalog.skill("private", "hidden", 2, "local");
        let root = CompletionRoot::new();
        root.file("private-file");
        let revoked = std::cell::Cell::new(false);
        struct Owner<'a>(&'a std::cell::Cell<bool>);
        impl Handler for Owner<'_> {
            fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
                sid == "s" && !self.0.get()
            }
            fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
                true
            }
            fn call(&mut self, _: &AuthorityConnection, _: &str, _: &Value) -> ControlResult {
                panic!("revoked access fell back to the host")
            }
        }
        let mut host = Owner(&revoked);
        let mut mount = WithDiscovery::new(
            &mut host,
            scope.discovery().with_workspace(&root.0, &json!({})),
        );
        let mut t = transport();
        let query = req("complete.path", json!({"session_id":"s","word":"@private"}));
        assert_eq!(
            t.dispatch(&mut mount, &query)["result"]["items"][0]["text"],
            "@file:private-file"
        );
        revoked.set(true);
        for (name, params) in [
            ("complete.path", json!({"session_id":"s","word":"@private"})),
            ("complete.slash", json!({"text":"/"})),
            ("commands.catalog", json!({})),
            ("tools.list", json!({"session_id":"s"})),
            ("session.resume", json!({"session_id":"s"})),
        ] {
            let reply = t.dispatch(&mut mount, &req(name, params));
            assert!(reply.get("error").is_some(), "{reply}");
            assert!(!reply.to_string().contains("private"));
        }
    }
}

mod completion_policy {
    use super::*;
    use amateras_agent::{
        tools::registry::{Names, ToolRegistry},
        tui_gateway::{command_discovery::Catalog, methods_tools::Discovery},
    };
    fn candidates(root: &CompletionRoot, session: &str, policy: &Value) -> Value {
        let names = Names::default();
        let registry = ToolRegistry::default();
        let catalog = Catalog::default();
        let mut h = Discovery::new(
            "user",
            "default",
            Some("s"),
            &catalog,
            &registry,
            &names,
            &names,
        )
        .with_workspace(&root.0, &json!({}));
        let mut t = transport();
        let request = req("complete.path", json!({"session_id":"s","word":"@source"}));
        assert_eq!(
            t.dispatch(&mut h, &request)["result"]["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let mut rebound = h.with_session_policy(session, policy);
        t.dispatch(&mut rebound, &request)["result"]["items"].clone()
    }
    #[test]
    fn replaced_root_drops_cache() {
        let old = CompletionRoot::new();
        old.file("source-old");
        let new = CompletionRoot::new();
        new.file("source-new");
        let rows = candidates(&old, "s", &json!({"cwd":new.0,"terminal_json":"{}"}));
        assert_eq!(rows[0]["text"], "@file:source-new");
        assert!(!rows.to_string().contains("old"));
    }
    #[test]
    fn malformed_or_remote_replacement_drops_cache() {
        let root = CompletionRoot::new();
        root.file("source");
        for terminal in [
            "null",
            "invalid",
            "[]",
            r#"{"TERMINAL_ENV":"ssh"}"#,
            r#"{"TERMINAL_CWD":"/other"}"#,
        ] {
            assert_eq!(
                candidates(&root, "s", &json!({"cwd":root.0,"terminal_json":terminal})),
                json!([])
            );
        }
        assert_eq!(
            candidates(&root, "s", &json!({"cwd":"relative","terminal_json":"{}"})),
            json!([])
        );
        assert_eq!(
            candidates(&root, "other", &json!({"cwd":root.0,"terminal_json":"{}"})),
            json!([])
        );
    }
}

mod preference_files {
    use super::*;
    use amateras_agent::{
        hermes_cli::config_backend::read_config_doc,
        tui_gateway::{
            contracts::config_free_tier_control::Preference,
            methods_config::{ProfilePreferences, WritePolicy},
        },
    };

    fn rpc(root: &CompletionRoot, method: &str, p: Value, locks: &[&str]) -> Value {
        let mut host = Host::default();
        let skins = ["default".into(), "slate".into()];
        let mut prefs = ProfilePreferences::new("user", "default", &root.0)
            .unwrap()
            .writable(WritePolicy {
                locked: locks,
                skins: &skins,
            })
            .mount(&mut host);
        transport().dispatch(&mut prefs, &req(method, p))
    }
    fn set(root: &CompletionRoot, key: &str, v: Value) -> Value {
        let r = rpc(root, "config.set", json!({"key":key,"value":v}), &[]);
        assert_eq!(r["result"]["key"], key, "{r}");
        r["result"].clone()
    }
    fn get(root: &CompletionRoot, key: &str) -> Value {
        let r = rpc(root, "config.get", json!({"key":key}), &[]);
        assert!(r["result"].get("value").is_some(), "{key} {r}");
        r["result"].clone()
    }
    #[test]
    fn round_trip_every_preference_after_reopening() {
        let r = CompletionRoot::new();
        let cases = [
            ("theme", " DARK ", "dark"),
            ("skin", "slate", "slate"),
            ("indicator", "ASCII", "ascii"),
            ("density", "toggle", "on"),
            ("battery", "yes", "on"),
            ("timestamps", "true", "on"),
            ("mouse", "scroll", "wheel"),
            ("statusbar", "bottom", "bottom"),
            ("focus", "enable", "on"),
            ("details_mode", "expanded", "expanded"),
            ("details_mode.tools", "hidden", "hidden"),
            ("details_mode.thinking", "collapsed", "collapsed"),
            ("details_mode.subagents", "hidden", "hidden"),
            ("details_mode.activity", "", ""),
            ("thinking_mode", "truncated", "truncated"),
            ("voice.voice_chat_mode", "chained", "chained"),
        ];
        let flags = [
            "display.in_app_tours",
            "display.in_app_tips",
            "display.message_reactions",
            "daybreak",
        ];
        assert_eq!(cases.len() + flags.len(), Preference::ALL.len());
        for (k, v, expected) in cases {
            let written = set(&r, k, json!(v));
            let read = get(&r, k);
            assert_eq!(read["value"], expected, "{k}");
            let key = Preference::lookup(k).unwrap();
            assert_eq!(
                key.decode(&written, true).unwrap(),
                key.decode(&read, false).unwrap()
            );
        }
        for k in flags {
            assert_eq!(set(&r, k, json!(true))["value"], true);
            assert_eq!(get(&r, k)["value"], true);
            assert_eq!(set(&r, k, json!(0))["value"], false);
            assert_eq!(get(&r, k)["value"], false);
        }
    }
    #[test]
    fn focus_is_reversible_and_status_does_not_create_a_file() {
        let r = CompletionRoot::new();
        let path = r.0.join("config.yaml");
        assert_eq!(set(&r, "focus", json!("?"))["tool_progress"], "all");
        assert!(!path.exists());
        std::fs::write(
            &path,
            "display:\n  tool_progress: new\n  other: preserved\n",
        )
        .unwrap();
        for s in ["on", "enabled", "show"] {
            assert_eq!(set(&r, "focus", json!(s))["tool_progress"], "off");
        }
        assert_eq!(set(&r, "focus", json!("disable"))["tool_progress"], "new");
        assert_eq!(
            read_config_doc(&r.0).unwrap()["display"]["other"],
            "preserved"
        );
    }
    #[test]
    fn one_locked_leaf_refuses_the_entire_edit() {
        for (key, v, lock) in [
            ("thinking_mode", "full", "display.details_mode"),
            ("details_mode", "hidden", "display.sections.tools"),
            ("details_mode", "expanded", "display.sections"),
            ("focus", "on", "display.focus_saved_tool_progress"),
            ("focus", "on", "display.tool_progress"),
            ("theme", "light", "display"),
            ("daybreak", "on", "agent.daybreak"),
            ("voice.voice_chat_mode", "auto", "voice"),
        ] {
            let root = CompletionRoot::new();
            let path = root.0.join("config.yaml");
            let original = "display:\n  sections:\n    tools: hidden\n";
            std::fs::write(&path, original).unwrap();
            let r = rpc(&root, "config.set", json!({"key":key,"value":v}), &[lock]);
            assert_eq!(
                r["error"]["message"], "permission_denied",
                "{key} {lock} {r}"
            );
            assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        }
    }
    #[test]
    fn legacy_modes_and_overrides() {
        let root = CompletionRoot::new();
        std::fs::write(root.0.join("config.yaml"),"display:\n  details_mode: expanded\n  tui_mouse: false\n  tui_statusbar: false\n  tui_theme: unknown\n  tui_status_indicator: 42\n").unwrap();
        for (k, v) in [
            ("mouse", "off"),
            ("statusbar", "off"),
            ("theme", "auto"),
            ("indicator", "kaomoji"),
            ("thinking_mode", "full"),
        ] {
            assert_eq!(get(&root, k)["value"], v);
        }
        assert_eq!(set(&root, "statusbar", json!("toggle"))["value"], "top");
        for (v, expected) in [
            (json!("toggle"), "all"),
            (json!(false), "off"),
            (json!("click"), "buttons"),
            (json!(0), "off"),
            (json!("any"), "all"),
        ] {
            assert_eq!(set(&root, "mouse", v)["value"], expected);
        }
        set(&root, "details_mode", json!("collapsed"));
        set(&root, "details_mode.tools", json!("hidden"));
        set(&root, "thinking_mode", json!("full"));
        assert_eq!(get(&root, "details_mode")["value"], "expanded");
        assert_eq!(get(&root, "details_mode.tools")["value"], "hidden");
        for _ in 0..2 {
            set(&root, "details_mode.tools", json!(""));
        }
        let saved = read_config_doc(&root.0).unwrap();
        assert!(saved["display"]["sections"].get("tools").is_none());
        assert_eq!(saved["display"]["sections"]["thinking"], "collapsed");
    }
    #[test]
    fn malformed_document_never_leaks_or_gets_replaced() {
        let r = CompletionRoot::new();
        let path = r.0.join("config.yaml");
        let original = "display: [BAD_DOCUMENT";
        std::fs::write(&path, original).unwrap();
        let response = rpc(&r, "config.set", json!({"key":"density","value":"on"}), &[]);
        assert_eq!(response["error"]["message"], "storage_unavailable");
        assert!(!response.to_string().contains("BAD_DOCUMENT"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    }
    #[test]
    fn invalid_parameters_leave_no_configuration() {
        let r = CompletionRoot::new();
        for p in [
            json!({"key":"details_mode.other","value":"expanded"}),
            json!({"key":"skin","value":"not-installed"}),
            json!({"key":"theme","value":"wrong"}),
            json!({"key":"focus","value":"sometimes"}),
            json!({"key":"daybreak","value":null}),
            json!({"key":"voice.voice_chat_mode","value":"wrong"}),
            json!({"key":"mouse","value":[]}),
            json!({"key":"density","value":"toggle","scope":"global"}),
            json!({"key":"yolo","value":"on"}),
            json!({"key":"skin","value":"../slate"}),
            json!({"key":"theme","value":"dark","session_id":null}),
        ] {
            let v = rpc(&r, "config.set", p.clone(), &[]);
            assert!(v.get("error").is_some(), "{p} {v}");
        }
        assert!(!r.0.join("config.yaml").exists());
    }
}

mod preference_boundary {
    use super::*;
    use amateras_agent::{
        hermes_cli::config_store::ConfigPatch,
        tui_gateway::{
            contracts::config_free_tier_control::{Preference, PreferenceValue},
            methods_config::{ProfilePreferences, WritePolicy},
        },
    };
    fn policy() -> WritePolicy<'static> {
        WritePolicy {
            locked: &[],
            skins: &[],
        }
    }
    #[test]
    fn default_denial_and_identity_binding() {
        let r = CompletionRoot::new();
        let mut t = transport();
        let mut h = Host::default();
        let get = req("config.get", json!({"key":"theme"}));
        let set = req("config.set", json!({"key":"theme","value":"dark"}));
        assert!(t.dispatch(&mut h, &get).get("error").is_some());
        for (user, profile) in [("user", "other"), ("other", "default")] {
            let mut prefs = ProfilePreferences::new(user, profile, &r.0)
                .unwrap()
                .writable(policy())
                .mount(&mut h);
            for q in [&get, &set] {
                assert_eq!(
                    t.dispatch(&mut prefs, q)["error"]["message"],
                    "permission_denied"
                );
            }
        }
        let mut prefs = ProfilePreferences::new("user", "default", &r.0)
            .unwrap()
            .mount(&mut h);
        assert_eq!(t.dispatch(&mut prefs, &get)["result"]["value"], "auto");
        assert_eq!(
            t.dispatch(&mut prefs, &set)["error"]["message"],
            "permission_denied"
        );
        assert!(t
            .dispatch(
                &mut prefs,
                &req("config.get", json!({"key":"theme","profile":"other"}))
            )
            .get("error")
            .is_some());
        assert!(!r.0.join("config.yaml").exists());
    }
    #[test]
    fn attached_and_revoked_sessions() {
        let r = CompletionRoot::new();
        let mut t = transport();
        let mut h = Host::default();
        let set = req(
            "config.set",
            json!({"session_id":"s","key":"theme","value":"light"}),
        );
        let mut prefs = ProfilePreferences::new("user", "default", &r.0)
            .unwrap()
            .writable(policy())
            .mount(&mut h);
        assert!(t.dispatch(&mut prefs, &set).get("error").is_some());
        assert!(!r.0.join("config.yaml").exists());
        let resume = t.dispatch(
            &mut prefs,
            &req("session.resume", json!({"session_id":"s"})),
        );
        assert_eq!(resume["result"]["session_id"], "s");
        assert_eq!(t.dispatch(&mut prefs, &set)["result"]["value"], "light");
        h.revoked = true;
        let mut prefs = ProfilePreferences::new("user", "default", &r.0)
            .unwrap()
            .writable(policy())
            .mount(&mut h);
        let toggle = req(
            "config.set",
            json!({"session_id":"s","key":"density","value":"toggle"}),
        );
        assert!(t.dispatch(&mut prefs, &toggle).get("error").is_some());
        assert_eq!(
            t.dispatch(&mut prefs, &req("config.get", json!({"key":"density"})))["result"]["value"],
            "off"
        );
    }
    #[test]
    fn managed_overlay_does_not_enter_local_file() {
        let r = CompletionRoot::new();
        let mut h = Host::default();
        let mut t = transport();
        let mut pinned = ConfigPatch::default();
        pinned
            .set
            .insert("display.tui_theme".into(), json!("light"));
        let mut prefs = ProfilePreferences::new("user", "default", &r.0)
            .unwrap()
            .managed(pinned)
            .writable(policy())
            .mount(&mut h);
        assert_eq!(
            t.dispatch(&mut prefs, &req("config.get", json!({"key":"theme"})))["result"]["value"],
            "light"
        );
        assert_eq!(
            t.dispatch(
                &mut prefs,
                &req("config.set", json!({"key":"theme","value":"dark"}))
            )["error"]["message"],
            "permission_denied"
        );
        assert_eq!(
            t.dispatch(
                &mut prefs,
                &req("config.set", json!({"key":"density","value":"on"}))
            )["result"]["value"],
            "on"
        );
        assert!(!std::fs::read_to_string(r.0.join("config.yaml"))
            .unwrap()
            .contains("theme"));
    }
    #[test]
    fn never_return_unrelated_profile_data() {
        let r = CompletionRoot::new();
        std::fs::write(r.0.join("config.yaml"),"display:\n  skin: {unrelated: OMIT_ME}\n  tui_theme: OMIT_ME\n  tool_progress: OMIT_ME\nprovider: OMIT_ME\n").unwrap();
        let mut h = Host::default();
        let mut t = transport();
        let mut prefs = ProfilePreferences::new("user", "default", &r.0)
            .unwrap()
            .mount(&mut h);
        for key in Preference::ALL {
            let v = t.dispatch(&mut prefs, &req("config.get", json!({"key":key.key()})));
            assert!(key.decode(&v["result"], false).is_some(), "{key:?} {v}");
            assert!(!v.to_string().contains("OMIT_ME"));
        }
        for k in ["full", "prompt", "terminal.cwd", "mcp", "approvals.mode"] {
            assert!(t
                .dispatch(&mut prefs, &req("config.get", json!({"key":k})))
                .get("error")
                .is_some());
        }
    }
    #[test]
    fn stale_or_noncanonical_responses_are_rejected() {
        use Preference::*;
        for (key, v) in [
            (Skin, json!({"key":"skin","value":"../bad"})),
            (Theme, json!({"key":"skin","value":"dark"})),
            (Theme, json!({"value":"light"})),
            (Mouse, json!({"key":"mouse","value":"toggle"})),
            (Focus, json!({"key":"focus","value":"off"})),
            (
                Focus,
                json!({"key":"focus","value":"on","tool_progress":"unknown"}),
            ),
            (Daybreak, json!({"key":"daybreak","value":"on"})),
        ] {
            assert_eq!(key.decode(&v, true), None);
        }
    }
    #[test]
    fn real_client_negotiates_and_uses_profile_without_a_session() {
        use amateras_terminal::gateway_client::{Failure, GatewayClient, Socket};
        use tungstenite::Message;
        let root = CompletionRoot::new();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let peer = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let mut link = Transport::new(
                grant(),
                "epoch",
                1,
                json!({"sources":["tui"],"parameters":[]}),
            )
            .unwrap();
            link.advertise(&["durable-admission-v1", "local-cli-create-v1"])
                .unwrap();
            let mut owner = Host::default();
            let mut host = ProfilePreferences::new("user", "default", &root.0)
                .unwrap()
                .writable(policy())
                .mount(&mut owner);
            ws.send(Message::text(link.ready().to_string())).unwrap();
            for name in [
                "runtime.describe",
                "config.set",
                "config.get",
                "config.set",
                "config.get",
            ] {
                let frame = ws.read().unwrap();
                let q: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                assert_eq!(q["method"], name);
                ws.send(Message::text(link.dispatch(&mut host, &q).to_string()))
                    .unwrap();
            }
        });
        let mut c = GatewayClient::new(Socket::explicit(&url).unwrap());
        use Preference::*;
        assert_eq!(c.preference(None, Theme), Err(Failure::NotSent));
        c.negotiate().unwrap();
        assert_eq!(
            c.set_preference(None, Skin, json!("../x")),
            Err(Failure::NotSent)
        );
        assert_eq!(c.preference(Some(""), Theme), Err(Failure::NotSent));
        let focus = PreferenceValue::Focus {
            enabled: true,
            tool_progress: "off".into(),
        };
        assert_eq!(
            c.set_preference(None, Focus, json!("toggle")).unwrap(),
            focus
        );
        assert_eq!(c.preference(None, Focus).unwrap(), focus);
        assert!(c
            .set_preference(Some("stale"), Focus, json!("toggle"))
            .is_err());
        assert_eq!(c.preference(None, Focus).unwrap(), focus);
        peer.join().unwrap();
    }
}
