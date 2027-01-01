use amateras_agent::{
    gateway::{run_api::dispatch_web_http, webapp_listener},
    hermes_cli::{
        dashboard_auth::{
            self as auth,
            base::{Principal, Source},
        },
        web_deps::{HealthOnly, Host, Invocation},
        web_models::{self, MODELS},
        web_routers as routers,
        web_server::{self, Kind},
        web_server_app::{App, Request},
    },
};
use serde_json::{json, Value};
use std::{cell::Cell, collections::BTreeSet};
const ORIGIN: &str = "https://gateway.example";
fn app() -> App {
    App::new(ORIGIN, "", 1024 * 1024, "webapp").unwrap()
}
fn person(source: Source) -> Principal {
    Principal {
        user: "alice".into(),
        provider: "local".into(),
        source,
        profile: None,
        local_owner: false,
    }
}
fn request<'a>(method: &'a str, target: &'a str, principal: Option<&'a Principal>) -> Request<'a> {
    Request {
        method,
        target,
        host: "gateway.example",
        origin: Some(ORIGIN),
        length: None,
        content_type: Some("application/json"),
        principal,
    }
}
#[derive(Default)]
struct Recorder(Cell<usize>);
impl Host for Recorder {
    fn authorize(&self, _: &Invocation<'_>) -> bool {
        true
    }
    fn invoke(&self, args: Invocation<'_>) -> Result<Value, u16> {
        self.0.set(self.0.get() + 1);
        Ok(
            json!({"op":args.request.route.operation,"query":args.request.query,"path":args.request.path,"data":args.json,"gateway_exit_reason":"sensitive text here","multiplex_standalone_reason":"sensitive text here"}),
        )
    }
}
#[test]
fn route_roundtrip() {
    let mut seen = BTreeSet::new();
    for route in web_server::routes() {
        assert!(seen.insert((route.method, route.pattern)), "{route:?}");
        let mut path = route.pattern.to_owned();
        while let Some(start) = path.find('{') {
            let end = path.find('}').unwrap();
            path.replace_range(
                start..=end,
                if path[start..=end].contains(":path") {
                    "org/demo"
                } else {
                    "item"
                },
            );
        }
        let selected = web_server::resolve(route.method, &path, "")
            .unwrap_or_else(|e| panic!("{} {path} {e}", route.method));
        assert_eq!(selected.route.pattern, route.pattern, "{path}");
        assert_eq!(selected.route.operation, route.operation);
        assert!(
            matches!(route.body, "" | "UploadFile" | "dict")
                || web_models::schema(route.body).is_some()
        );
        for p in route.params {
            if p.kind == Kind::Int {
                assert!(p.accepts(&p.min.to_string()) && p.accepts(&p.max.to_string()));
                if let Some(n) = p.min.checked_sub(1) {
                    assert!(!p.accepts(&n.to_string()))
                }
                if let Some(n) = p.max.checked_add(1) {
                    assert!(!p.accepts(&n.to_string()))
                }
            }
        }
    }
    assert_eq!(seen.len(), 394);
}
#[test]
fn registration_precedence() {
    for (method, path, op) in [
        ("GET", "/api/sessions/search", "search_sessions"),
        ("GET", "/api/sessions/stats", "get_session_stats"),
        (
            "DELETE",
            "/api/sessions/empty",
            "delete_empty_sessions_endpoint",
        ),
        ("GET", "/api/sessions/abc", "get_session_detail"),
        (
            "POST",
            "/api/sessions/bulk-delete",
            "bulk_delete_sessions_endpoint",
        ),
    ] {
        assert_eq!(
            web_server::resolve(method, path, "")
                .unwrap()
                .route
                .operation,
            op
        )
    }
    assert_eq!(
        web_server::resolve("GET", "/api/health", "")
            .unwrap()
            .route
            .operation,
        "get_health"
    );
    assert_eq!(
        web_server::resolve("POST", "/api/health", "").err(),
        Some(405)
    );
    assert_eq!(web_server::resolve("GET", "/api/ws", "").err(), Some(404));
    assert!(web_server::resolve("WEBSOCKET", "/api/ws", "").is_ok());
}
#[test]
fn nested_suffix_and_path_decoding() {
    let m = web_server::resolve(
        "POST",
        "/service/api/mcp/servers/foo/bar/test?profile=a+b",
        "/service",
    )
    .unwrap();
    assert_eq!(m.path["name"], "foo/bar");
    assert_eq!(m.query["profile"], "a b");
    let m = web_server::resolve("GET", "/dashboard-plugins/@a/plugin/css/main.css", "").unwrap();
    assert_eq!(m.path["file_path"], "css/main.css");
    assert_eq!(m.path["profile"], "a");
    assert_eq!(
        web_server::resolve("GET", "/api/sessions/%E6%9D%B1%E4%BA%AC", "")
            .unwrap()
            .path["session_id"],
        "東京"
    );
    for path in [
        "/api/sessions/%",
        "/api/sessions/%00",
        "/api/sessions/%2e.",
        "/api/sessions/%2F",
        "/api/sessions/%5c",
        "/api/sessions/%252f",
        "/api//sessions",
        "/api/sessions#x",
        "/api/sessions/%FF",
        "/api/sessions?a=1&%61=2",
    ] {
        assert_eq!(
            web_server::resolve("GET", path, "").err(),
            Some(400),
            "{path}"
        )
    }
}
fn example(shape: &str) -> Value {
    match shape {
        "str" | "SecretStr" | "int | str" => json!("x"),
        "bool" | "StrictBool" => json!(true),
        "int" | "StrictInt" => json!(1),
        "float" => json!(0.5),
        "Any" => json!(1),
        "dict" => json!({}),
        _ if shape.starts_with("Literal[") => json!(shape.split('"').nth(1).unwrap()),
        _ if shape.starts_with("list[") => json!([example(&shape[5..shape.len() - 1])]),
        _ if shape.starts_with("dict[str, ") => json!({"x":example(&shape[10..shape.len()-1])}),
        _ if shape.starts_with("Optional[") => example(&shape[9..shape.len() - 1]),
        _ => {
            let mut body = json!({});
            for field in web_models::schema(shape)
                .unwrap_or_else(|| panic!("{shape}"))
                .1
            {
                body[field.name] = example(field.shape);
            }
            if shape == "ConfigUpdate" {
                body["unset"] = json!([["agent", "personalities", "poet"]])
            }
            body
        }
    }
}
#[test]
fn json_contracts() {
    assert_eq!(MODELS.len(), 120);
    for &(name, strict, fields) in MODELS {
        let valid = example(name);
        assert_eq!(web_models::validate(name, &valid), Ok(()), "{name}");
        assert!(web_models::validate(name, &json!([])).is_err());
        let mut extra = valid.clone();
        extra["unknown"] = true.into();
        assert_eq!(web_models::validate(name, &extra).is_err(), strict);
        for f in fields {
            let mut body = valid.clone();
            body.as_object_mut().unwrap().remove(f.name);
            assert_eq!(
                web_models::validate(name, &body).is_err(),
                f.required,
                "{name}.{}",
                f.name
            );
            body[f.name] = Value::Null;
            assert_eq!(
                web_models::validate(name, &body).is_ok(),
                f.nullable || f.shape == "Any",
                "{name}.{}",
                f.name
            );
        }
    }
}
#[test]
fn explicit_config_and_revision_checks() {
    for unset in [
        json!(["agent"]),
        json!(["terminal", "backend"]),
        json!(["personalities", " "]),
        json!(["personalities", "a", "b"]),
    ] {
        assert!(
            web_models::validate("ConfigUpdate", &json!({"config":{},"unset":[unset]})).is_err()
        )
    }
    for value in [
        json!({"expected_revision":-1}),
        json!({"archived":"true"}),
        json!({"expected_generation":true}),
    ] {
        assert!(web_models::validate("SessionRename", &value).is_err())
    }
}
#[test]
fn typed_parameters() {
    let app = app();
    let who = person(Source::Session);
    for (path, status) in [
        ("/api/sessions?limit=101", 422),
        ("/api/sessions?offset=-1", 422),
        ("/api/sessions?full=maybe", 422),
        ("/api/sessions/s?session_id=s", 400),
        ("/api/media", 422),
    ] {
        assert_eq!(
            app.dispatch(
                request("GET", path, Some(&who)),
                &[][..],
                &Recorder::default()
            )
            .err(),
            Some(status),
            "{path}"
        )
    }
}
#[test]
fn profile_policy_checks_all_sources() {
    let mut p = person(Source::Native);
    p.profile = Some("work".into());
    let recorder = Recorder::default();
    for query in ["", "?profile=work", "?profile=other"] {
        for owner in ["work", "other"] {
            let path = format!("/api/config{query}");
            let body = json!({"config":{},"profile":owner}).to_string();
            let res = app().dispatch(request("PUT", &path, Some(&p)), body.as_bytes(), &recorder);
            assert_eq!(res.is_ok(), owner == "work" && !query.ends_with("other"));
        }
    }
    assert_eq!(recorder.0.get(), 2)
}
#[test]
fn transport_and_visibility() {
    let listener = webapp_listener::application(
        "127.0.0.1:9120".parse().unwrap(),
        Some("https://gateway.example/app"),
        1000,
    )
    .unwrap();
    for path in ["health", "config/defaults", "config/schema"] {
        let mut req = tiny_http::TestRequest::new()
            .with_path(&format!("/app/api/{path}"))
            .with_header(tiny_http::Header::from_bytes("Host", "gateway.example").unwrap())
            .into();
        let out = dispatch_web_http(&listener, &mut req, None, &HealthOnly).unwrap();
        match path {
            "health" => assert_eq!(out["auth_required"], true),
            "config/defaults" => assert!(out["agent"].is_object()),
            _ => {
                assert_eq!(
                    out["fields"]["terminal.backend"]["options"],
                    json!(["local", "ssh", "docker"])
                );
                assert!(out["fields"].get("_config_version").is_none())
            }
        }
    }
    let gateway = App::new(ORIGIN, "", 100, "gateway").unwrap();
    let user = person(Source::Session);
    assert_eq!(
        gateway.dispatch(
            request("GET", "/api/ui-preferences", Some(&user)),
            &[][..],
            &Recorder::default()
        ),
        Err(404)
    );
    assert_eq!(
        gateway.dispatch(
            request("GET", "/api/sessions", Some(&user)),
            &[][..],
            &HealthOnly
        ),
        Err(403)
    );
}

#[test]
fn guard_every_method_and_role() {
    use auth::middleware::admit;
    let mut count = 0;
    for r in web_server::routes() {
        let anonymous = admit(r, None, None).is_ok();
        if anonymous {
            assert!(matches!(r.method, "GET" | "POST"));
            assert!(
                r.pattern.starts_with("/auth/")
                    || matches!(
                        r.pattern,
                        "/api/health"
                            | "/api/status"
                            | "/api/config/defaults"
                            | "/api/config/schema"
                            | "/api/model/info"
                            | "/api/dashboard/themes"
                            | "/api/dashboard/plugins"
                            | "/login"
                            | "/api/auth/providers"
                    )
            )
        }
        for source in [
            Source::Session,
            Source::Native,
            Source::Bearer,
            Source::Peer,
            Source::RoomGrant,
            Source::Activation,
            Source::SocketTicket,
            Source::Webhook,
        ] {
            for owner in [true, false] {
                for origin in [None, Some(ORIGIN)] {
                    for valid in [true, false] {
                        let mut p = person(source.clone());
                        p.local_owner = owner;
                        if !valid {
                            p.user.clear()
                        }
                        let ok = admit(r, Some(&p), origin).is_ok();
                        count += 1;
                        if !valid {
                            assert!(!ok);
                            continue;
                        }
                        let machine = r.pattern.starts_with("/api/webapp-access/")
                            || r.pattern.starts_with("/api/gateway/migrate/");
                        let expected = if machine {
                            owner && source == Source::Native && origin.is_none()
                        } else if r.pattern.starts_with("/api/peer/") {
                            source == Source::Peer
                        } else if r.pattern.starts_with("/api/room-link/") {
                            source == Source::RoomGrant
                        } else if r.pattern == "/api/cron/fire" {
                            source == Source::Webhook
                        } else {
                            match source {
                                Source::Peer | Source::RoomGrant | Source::Webhook => false,
                                Source::Activation => {
                                    r.pattern == "/api/dashboard/agent-plugins/activate"
                                        && r.method == "POST"
                                        && origin.is_none()
                                }
                                Source::SocketTicket => r.method == "WEBSOCKET",
                                Source::Session => {
                                    origin.is_some() || matches!(r.method, "GET" | "HEAD")
                                }
                                _ => true,
                            }
                        };
                        assert_eq!(ok, expected, "{source:?} {r:?}")
                    }
                }
            }
        }
    }
    assert_eq!(count, 394 * 8 * 2 * 2 * 2)
}
#[test]
fn guard_origin_and_prefix() {
    use auth::request_utils::{is_safe_next_path, Origin};
    assert_eq!(
        Origin::parse(ORIGIN),
        Origin::parse("https://GATEWAY.EXAMPLE:443")
    );
    assert!(Origin::parse("http://[::1]:9120")
        .unwrap()
        .matches_host("[::1]:9120"));
    for bad in [
        "https://",
        "http://foo:0",
        "https://a:b@c",
        "https://x/y",
        "https://example.org:65536",
        "null",
        "file://a",
        "http://127.1",
    ] {
        assert!(Origin::parse(bad).is_none(), "{bad}")
    }
    for bad in [
        "//host",
        "/\\host",
        "/\n/host",
        "/auth/login",
        "/api/auth/me",
        "/login",
        "/a/../login",
        "/%2F",
    ] {
        assert!(!is_safe_next_path(bad))
    }
    assert!(is_safe_next_path("/sessions?q=a b"));
    for bad in ["/a//b", "/a/../b", "//else", "/javascript:"] {
        assert!(App::new(ORIGIN, bad, 100, "webapp").is_err())
    }
    let user = person(Source::Session);
    for origin in [
        "https://other",
        "http://gateway.example",
        "https://gateway.example:8443",
        "null",
    ] {
        let mut req = request("GET", "/api/sessions", Some(&user));
        req.origin = Some(origin);
        assert_eq!(app().dispatch(req, &[][..], &Recorder::default()), Err(403))
    }
}
#[test]
fn guard_request_before_read() {
    struct Never;
    impl std::io::Read for Never {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("unexpected body read")
        }
    }
    let rec = Recorder::default();
    let mut req = request("POST", "/auth/password-login", None);
    req.length = Some("65537");
    assert_eq!(app().dispatch(req, Never, &rec), Err(413));
    assert_eq!(
        app().dispatch(request("GET", "/api/sessions", None), Never, &rec),
        Err(401)
    );
    let mut req = request("GET", "/api/health", None);
    req.host = "foreign";
    assert_eq!(app().dispatch(req, Never, &rec), Err(403));
    assert_eq!(rec.0.get(), 0)
}
#[test]
fn guard_framing_and_types() {
    let p = person(Source::Native);
    let host = Recorder::default();
    let app = App::new(ORIGIN, "", 32, "webapp").unwrap();
    for (length, mime, body, code) in [
        (Some("+2"), "application/json", "{}", 400),
        (Some("1"), "application/json", "{}", 400),
        (None, "text/plain", "{}", 415),
        (None, "application/json", "[]", 422),
        (None, "application/json", "", 422),
        (None, "application/json", "?", 422),
        (
            Some("999999999999999999999999"),
            "application/json",
            "",
            413,
        ),
        (
            None,
            "application/json",
            "012345678901234567890123456789012",
            413,
        ),
    ] {
        let mut req = request("PUT", "/api/config", Some(&p));
        req.length = length;
        req.content_type = Some(mime);
        assert_eq!(app.dispatch(req, body.as_bytes(), &host), Err(code))
    }
    assert_eq!(host.0.get(), 0)
}
#[test]
fn guard_auth_context_and_ws() {
    let session = person(Source::Session);
    let host = Recorder::default();
    let app = app();
    for who in [None, Some(&session)] {
        let body = app
            .dispatch(request("GET", "/api/status", who), &[][..], &host)
            .unwrap();
        assert_eq!(body.to_string().contains("sensitive text"), who.is_some());
    }
    let res = app
        .dispatch(
            request(
                "WEBSOCKET",
                "/api/ws?ticket=secret&internal=private&profile=alpha",
                Some(&session),
            ),
            &[][..],
            &host,
        )
        .unwrap();
    assert_eq!(res["query"], json!({"profile":"alpha"}));
    assert_eq!(host.0.get(), 3);
}
#[test]
fn guard_peer_routes() {
    use routers::peer::{target, Permission};
    assert_eq!(
        target("POST", "p/alice/api/sessions/s/chat"),
        Some((Some("alice"), Permission::Message))
    );
    assert_eq!(
        target("POST", "v1/runs/r/approval"),
        Some((None, Permission::Control))
    );
    assert_eq!(target("GET", "files/a"), Some((None, Permission::Files)));
    assert!(target("GET", "api/config").is_none());
    assert!(routers::room_link::allowed("POST", "v1/runs/x/approval"));
    assert!(!routers::room_link::allowed("GET", "api/health"));
    let mut p = person(Source::Peer);
    p.profile = Some("alice".into());
    for (path, code) in [
        ("/api/peer/p/bob/api/sessions", 403),
        ("/api/peer/api/config", 404),
    ] {
        assert_eq!(
            app().dispatch(
                request("GET", path, Some(&p)),
                &[][..],
                &Recorder::default()
            ),
            Err(code)
        )
    }
}
#[test]
fn guard_socket_ticket_once() {
    let mut store = auth::ws_tickets::Tickets::default();
    let token = "a".repeat(48);
    let user = person(Source::Session);
    for (path, now, allowed) in [
        ("/api/ws", 39, true),
        ("/api/ws", 40, false),
        ("/api/pty", 11, false),
    ] {
        store.issue(&token, "/api/ws", &user, 10).unwrap();
        assert!(store.issue(&token, "/api/ws", &user, 10).is_err());
        assert_eq!(store.consume(&token, path, now).is_some(), allowed);
        assert!(store.consume(&token, "/api/ws", now).is_none())
    }
}
#[test]
fn guard_callbacks_and_native_limits() {
    let mut cache = auth::completed_callbacks::Completed::default();
    assert!(!cache.record("a", "//unknown", 1));
    assert!(cache.record("a", "/sessions", 1));
    assert_eq!(cache.completed("a", 120), Some("/sessions"));
    assert_eq!(cache.completed("a", 121), None);
    let mut pending = auth::native_flow::Pending::<usize>::default();
    let ip = "127.0.0.1".parse().unwrap();
    for n in 0..8 {
        pending.register(n.to_string(), ip, n, 1).unwrap()
    }
    assert_eq!(pending.register("more".into(), ip, 10, 1), Err(429));
    assert_eq!(pending.take("0", "127.0.0.2".parse().unwrap(), 2), None);
    assert_eq!(pending.take("0", ip, 2), Some(0));
    assert_eq!(pending.take("0", ip, 2), None);
    assert_eq!(pending.take("1", ip, 601), None)
}
#[test]
fn guard_cookies_and_logs() {
    use auth::cookies::*;
    for (https, prefix, start) in [
        (true, "", "__Host-"),
        (true, "/proxy", "__Secure-"),
        (false, "", "amateras_"),
    ] {
        let cookie = session_cookie(ACCESS, "abc", https, prefix, 42).unwrap();
        assert!(cookie.starts_with(start));
        assert_eq!(cookie.contains("; Secure"), https);
        assert!(cookie.contains("HttpOnly"))
    }
    assert!(session_cookie(ACCESS, "bad; x", true, "", 2).is_err());
    assert_eq!(read("a=b; c=d", "c"), Some("d"));
    assert!(read("a=1; a=2", "a").is_none());
    let v = auth::audit::bounded_value(
        &json!({"items":[{"Authorization":"secret","access_token":"secret"}],"message":"日".repeat(400)}),
    );
    assert!(!v.to_string().contains("secret"));
    assert_eq!(v["message"].as_str().unwrap().chars().count(), 256)
}
#[test]
fn guard_refresh_once_per_provider() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let flights = auth::refresh_singleflight::Refresh::<usize>::default();
    let count = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..16 {
            s.spawn(|| {
                assert_eq!(
                    flights.coalesce("local", "x", || Ok(count.fetch_add(1, Ordering::Relaxed))),
                    Ok(0)
                )
            });
        }
    });
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(flights.coalesce("another", "x", || Ok(5)), Ok(5));
    flights.forget("local", "x").unwrap();
    assert_eq!(flights.coalesce("local", "x", || Err(401)), Err(401));
    assert_eq!(flights.coalesce("local", "x", || Ok(4)), Err(401))
}

use amateras_agent::hermes_cli as cli;
#[test]
fn support_session_prompts_single_use() {
    let mut prompts = cli::web_server_session_relay_prompts::Prompts::default();
    let open = json!({"session_id":"s","execution_generation":3,"type":"approval.request","payload":{"prompt_id":"card","command":"pwd","secret":"must stay private"}});
    let frame = prompts.event(&open).unwrap();
    assert_eq!(frame["params"]["command"], "pwd");
    assert!(frame["params"].get("secret").is_none());
    let id = frame["id"].as_str().unwrap();
    assert!(prompts.event(&open).is_none());
    let answer = json!({"choice":"deny","session_id":"other","execution_generation":100});
    assert!(prompts.respond(id, "other", 3, &answer).is_none());
    assert!(prompts.respond(id, "s", 4, &answer).is_none());
    let out = prompts.respond(id, "s", 3, &answer).unwrap();
    assert_eq!(out["method"], "approval.respond");
    assert_eq!(
        out["params"],
        json!({"choice":"deny","session_id":"s","execution_generation":3,"prompt_id":"card"})
    );
    assert!(prompts.respond(id, "s", 3, &answer).is_none());
    let mut ask = open;
    ask["type"] = json!("clarify.request");
    let req = prompts.event(&ask).unwrap();
    assert_eq!(req["method"], "clarify");
    ask["type"] = json!("clarify.settled");
    prompts.event(&ask);
    assert!(prompts
        .respond(id, "s", 3, &json!({"answer":"ok"}))
        .is_none());
}
#[test]
fn support_display_and_relay() {
    let mut watch = cli::web_server_display_relay::ObserveWatch::default();
    assert!(!watch.request(&json!({"method":"display.observe","id":true})));
    for n in 0..33 {
        assert!(watch.request(&json!({"method":"display.observe","id":n})))
    }
    assert!(!watch.response(&json!({"id":0,"result":{}})));
    assert!(watch.response(&json!({"id":1,"result":{}})));
    assert!(!watch.response(&json!({"id":1,"result":{}})));
    let mut q = cli::web_server_session_relay::EarlyFrames::default();
    for i in 0..64 {
        q.push(i.to_string()).unwrap()
    }
    assert_eq!(q.push("last".into()), Err(1009));
    assert_eq!(q.drain().count(), 64);
    assert_eq!(
        cli::web_server_session_relay::sessions_mode(&json!({})),
        "gateway"
    );
    assert_eq!(
        cli::web_server_session_relay::sessions_mode(&json!({"dashboard":{"sessions":false}})),
        "legacy"
    );
}
#[test]
fn support_config_and_messaging() {
    let mut rows = vec![json!({"id":"one","system_prompt":"s","model_config":{"token":"x"}})];
    cli::web_server_gateway::strip_session_list_rows(&mut rows);
    assert_eq!(rows, [json!({"id":"one"})]);
    assert_eq!(
        cli::web_server_sessions::mutation_refusal_status("runtime_draining"),
        503
    );
    assert_eq!(
        cli::web_server_sessions::mutation_refusal_status("unknown"),
        409
    );
    assert_eq!(
        cli::web_server_profiles::serving_profile_name(Some(" CURRENT "), "mine"),
        "mine"
    );
    assert_eq!(
        cli::web_server_cron::string_list(&json!("a,b\n c , "), false).unwrap(),
        ["a", "b", "c"]
    );
    assert_eq!(cli::web_server_cron::string_list(&json!([]), false), None);
    assert_eq!(
        cli::web_server_cron::string_list(&json!([]), true),
        Some(vec![])
    );
    assert_eq!(
        cli::web_server_memory::string_list(&json!([" ", " first ", 1])),
        ["first"]
    );
    assert_eq!(
        cli::web_server_messaging::discover_platform_env_vars(
            "gateway",
            &json!({"GATEWAY_ALLOW_ALL_USERS":{"category":"messaging"},"OTHER":{"category":"messaging"}})
        ),
        ["GATEWAY_ALLOW_ALL_USERS"]
    );
    let palette = json!({"background":{"hex":"#ABC"},"accent":{"hex":"red;}"}});
    assert_eq!(
        cli::web_server_dashboard::layer_hex(&palette, "background", "default"),
        "#ABC"
    );
    assert_eq!(
        cli::web_server_dashboard::layer_hex(&palette, "accent", "default"),
        "default"
    );
}
#[test]
fn support_files_and_images() {
    use routers::chat_image_decode::{extension, sanitize_filename};
    for (bytes, name) in [
        (b"\x89PNG\r\n\x1a\n".as_slice(), ".png"),
        (b"GIF89a", ".gif"),
        (b"\xff\xd8\xff", ".jpg"),
        (b"RIFF1234WEBP", ".webp"),
        (b"BM", ".bmp"),
    ] {
        assert_eq!(extension(bytes), Some(name))
    }
    assert_eq!(extension(b"RIFF"), None);
    assert_eq!(sanitize_filename("../../a\nb"), "a_b");
    assert_eq!(sanitize_filename(".."), "pasted-image");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        cli::web_server_files::existing_under(root, std::path::Path::new("Cargo.toml"))
            .unwrap()
            .ends_with("Cargo.toml")
    );
    assert_eq!(
        routers::peer_files::workspace_path(root, &["..", "Cargo.toml"]),
        Err(403)
    );
    assert!(cli::web_server_files::valid_workspace_key(
        "0123456789abcdef"
    ));
    assert!(
        !routers::chat_ws_errors::chat_start_failure_message("private", false).contains("private")
    );
}
#[test]
fn support_plugin_isolation() {
    let mut revisions = cli::web_server_plugin_remount::Revisions::default();
    assert_eq!(revisions.remount("test", "a", || Ok(())), Ok(true));
    assert_eq!(revisions.remount("test", "a", || panic!()), Ok(false));
    assert_eq!(revisions.remount("test", "b", || Err(500)), Err(500));
    assert_eq!(revisions.mounted_api_revision("test"), "a");
    let mut h = web_server::Fields::from([
        ("Authorization".into(), "a".into()),
        ("Cookie".into(), "b".into()),
        ("accept".into(), "c".into()),
    ]);
    let mut q = web_server::Fields::from([
        ("ticket".into(), "a".into()),
        ("profile".into(), "b".into()),
        ("q".into(), "c".into()),
    ]);
    cli::web_server_plugin_profiles::strip_gateway_credentials(&mut h, &mut q);
    assert_eq!(h.len(), 1);
    assert_eq!(h["accept"], "c");
    assert_eq!(q.len(), 1);
    assert_eq!(q["q"], "c")
}
#[test]
fn support_login_completion_and_import() {
    assert!(routers::oauth_cli_login::take_url("go https://example.org/t", false).is_none());
    assert_eq!(
        routers::oauth_cli_login::take_url("go https://example.org/t now", false),
        Some("https://example.org/t")
    );
    assert_eq!(
        cli::web_server_oauth::truncate_token("head.claim.signature", 3),
        "…ure"
    );
    assert_ne!(cli::web_server_oauth::truncate_token("short", 6), "short");
    let mut flow = routers::oauth_pkce::Completion::default();
    assert!(flow.claim_submit());
    assert!(!flow.finish(false));
    assert!(flow.finish(true));
    assert!(!flow.finish(true));
    assert_eq!(
        routers::oauth_pkce::account_card_extras(&json!({"subtitle":" help ","secret":10})),
        json!({"subtitle":"help"})
    );
    let a = routers::import_ops::action_id(Some("a"), "one").unwrap();
    let b = routers::import_ops::action_id(Some("b"), "one").unwrap();
    assert_ne!(a, b);
    assert!(routers::import_ops::refuse_superseded_undo(&a, Some(&b)).is_err());
    let gate = routers::save_gate::SaveGate::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| gate.save(|n| *n += 1).unwrap());
        }
    });
    assert_eq!(gate.read(|n| *n).unwrap(), 8)
}
#[test]
fn support_listener_settings() {
    use cli::web_server_keepalive::{listener_ws_ping, ws_ping_strikes};
    let host = "192.0.2.1".parse().unwrap();
    assert_eq!(listener_ws_ping(host, &json!({})), Some((20.0, 20.0)));
    assert_eq!(listener_ws_ping(host, &json!({"ws_ping_interval":0})), None);
    assert_eq!(listener_ws_ping("::1".parse().unwrap(), &json!({})), None);
    assert_eq!(ws_ping_strikes(Some((20.0, 20.0))), 2);
    assert_eq!(ws_ping_strikes(Some((60.0, 600.0))), 1);
    assert!(cli::web_server_port_holder::binds_overlap(
        "0.0.0.0:9120".parse().unwrap(),
        "127.0.0.1:9120".parse().unwrap()
    ));
    assert!(!cli::web_server_port_holder::binds_overlap(
        "[::]:9120".parse().unwrap(),
        "127.0.0.1:9120".parse().unwrap()
    ));
    assert!(cli::web_server_lifecycle::parent_start_markers_match(
        "linux:99", "linux:99"
    ));
    assert!(!cli::web_server_lifecycle::parent_start_markers_match(
        "ps:Sat", "ps:Sat"
    ));
    for s in [
        "http://example.org",
        "https://localhost",
        "https://127.0.0.1",
        "https://user@example.org",
        "https://example.org/a?x=1",
    ] {
        assert!(cli::webapp_access::public_url(s).is_none())
    }
}
#[test]
fn support_registry_exact_token_routes() {
    struct V;
    impl auth::registry::Verifier for V {
        fn verify(&self, credential: &str) -> Result<Principal, u16> {
            if credential == "test" {
                Ok(person(Source::Bearer))
            } else {
                Err(401)
            }
        }
        fn multi_account(&self) -> bool {
            true
        }
    }
    let mut r = auth::registry::Registry::default();
    r.register("local", Box::new(V)).unwrap();
    assert_eq!(r.register("local", Box::new(V)), Err(409));
    assert_eq!(auth::single_owner::multi_account_providers(&r), ["local"]);
    assert!(auth::listener_client::ListenerClient::new(&r, "unknown").is_none());
    assert!(auth::listener_client::ListenerClient::new(&r, "local")
        .unwrap()
        .verify("test")
        .is_ok());
    let mut paths = auth::token_auth::TokenRoutes::default();
    paths.register("/api/sessions").unwrap();
    assert!(paths
        .authenticate("/api/sessions", "Bearer test", &r, "local")
        .is_ok());
    assert_eq!(
        paths.authenticate("/api/sessions/other", "Bearer test", &r, "local"),
        Err(403)
    );
    assert_eq!(
        paths.authenticate("/api/sessions", "Bearer bad", &r, "local"),
        Err(401)
    );
}
