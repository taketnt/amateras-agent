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
    let mut catalog = Catalog::builtin(|cmd| cmd == "new");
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
        "/reset"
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
