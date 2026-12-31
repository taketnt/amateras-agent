use amateras_agent::{
    agent::{
        terminal_env_provider::{
            Binding, Capabilities, Check, Resources, Settings, SetupUi, Status, BUILTINS,
        },
        turn_tool_round::RegisteredTools,
    },
    approval::{
        boundary::boundary_facts,
        context::{ApprovalContext, ScopedGate},
        gate::Choice,
    },
    hermes_cli::{
        config_backend::read_config_doc,
        setup_terminal::{save_terminal_setup, setup_terminal_backend, terminal_command},
        terminal_env::{apply_terminal_env, Env, KEYS},
    },
    terminal_backends::{
        backends::{task_env_type, BackendRegistry, Environment, SessionRequest},
        config::{parse_switch, resolve_settings},
        conformance::{Operation, RecordingSandboxProvider, STUB_BACKEND},
        environment_session_env::SessionEnv,
        hosted_scope::SandboxIdentity as Owner,
        lifecycle::Lifecycle,
        plugin::{Kind, Opening, Provider, SandboxIdentity},
        streams::{ApprovedLaunch, ExecutionHost, Poll, ProcessHandle, Scope, TerminalResult},
        terminal_scope::{
            build_profile_terminal_scope, load_profile_terminal_scope, TerminalScope,
        },
    },
    tools::{
        registry::ToolRegistry,
        schemas::{get_tool_definitions, BuildOptions},
        terminal_tool::TerminalTool,
        terminal_tool_guards::{validate_workdir, Plan},
        terminal_tool_result::{exit_code_meaning, foreground},
    },
    Agent,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "terminal-route-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn doc(&self) -> Value {
        read_config_doc(&self.0).unwrap()
    }
    fn cli(&self, words: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_amateras"))
            .env_clear()
            .env("AMATERAS_HOME", &self.0)
            .args(["setup", "terminal"])
            .args(words)
            .output()
            .unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
fn scope() -> Scope {
    Scope {
        session_key: "active".into(),
        session_id: "sid".into(),
        generation: 17,
    }
}
fn ctx() -> ApprovalContext {
    ApprovalContext {
        session_key: scope().session_key,
        session_id: scope().session_id,
        requester_id: "alice".into(),
        platform: "cli".into(),
        surface: "cli".into(),
        ..Default::default()
    }
}
fn gate(choice: &str) -> ScopedGate {
    ScopedGate::new(
        "active",
        &json!({"tools":{"terminal":choice}}),
        |_, _, _| Choice::Deny,
    )
    .unwrap()
}
fn principal() -> SandboxIdentity {
    SandboxIdentity::new("tenant", "alice", "agent").unwrap()
}
fn profile(doc: Value, hosted: bool) -> TerminalScope {
    build_profile_terminal_scope(
        Path::new("/profile"),
        hosted.then(|| Owner::new("tenant", "agent").unwrap()),
        &json!({}),
        &Env::new(),
        &Env::new(),
        &json!({"terminal":doc}),
        &json!({}),
    )
    .unwrap()
}
fn request() -> SessionRequest {
    SessionRequest {
        scope: scope(),
        principal: Some(principal()),
        environment: SessionEnv::default(),
        output_limit: 4096,
        remote_home: None,
    }
}
fn sandbox() -> (
    BackendRegistry,
    Arc<RecordingSandboxProvider>,
    TerminalScope,
) {
    let p = Arc::new(RecordingSandboxProvider::default());
    p.admit(&scope(), &principal()).unwrap();
    let mut registry = BackendRegistry::default();
    registry
        .register_terminal_environment_provider(p.clone())
        .unwrap();
    (registry, p, profile(json!({"backend":STUB_BACKEND}), true))
}
fn open(registry: &BackendRegistry, policy: &TerminalScope) -> Environment {
    registry
        .create_prepared(registry.prepare(policy, "first", request()).unwrap())
        .unwrap()
}

#[test]
fn builtin_listing_and_unknown_backend() {
    let home = Home::new();
    assert_eq!(BUILTINS, ["local", "ssh", "docker"]);
    let out = home.cli(&["--list"]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap().lines().count(), 3);
    assert!(!home.0.join("config.yaml").exists());
    fs::write(
        home.0.join("config.yaml"),
        "terminal: {backend: missing_extension}\n",
    )
    .unwrap();
    let text = String::from_utf8(home.cli(&[]).stdout).unwrap();
    assert!(text.contains("unregistered") && !text.contains("* local"));
    assert!(!home.cli(&["missing_extension", "--apply"]).status.success());
    let policy =
        load_profile_terminal_scope(&home.0, None, &Env::new(), &Env::new(), &json!({})).unwrap();
    assert_eq!(policy.terminal_env("TERMINAL_ENV", ""), "missing_extension");
    assert!(BackendRegistry::default()
        .prepare(&policy, "one", request())
        .is_err())
}
#[test]
fn cli_never_connects_or_overwrites_siblings() {
    let home = Home::new();
    let path = home.0.join("config.yaml");
    let original="model: demo\nterminal: {env_type: local, cwd: /host, unrelated: keep, docker_env: {VALUE: private_value}}\n";
    fs::write(&path, original).unwrap();
    let preview = home.cli(&["ssh", "--host", "box.invalid", "--port", "2200"]);
    assert!(preview.status.success());
    assert!(!String::from_utf8(preview.stdout)
        .unwrap()
        .contains("private_value"));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let applied = home.cli(&[
        "ssh",
        "--host",
        "box.invalid",
        "--port",
        "2200",
        "--user",
        "demo",
        "--apply",
    ]);
    assert!(applied.status.success(), "{applied:?}");
    let doc = home.doc();
    assert_eq!(doc["model"], "demo");
    assert_eq!(doc["terminal"]["cwd"], "~");
    assert_eq!(doc["terminal"]["ssh_port"], 2200);
    assert_eq!(doc["terminal"]["ssh_user"], "demo");
    assert!(doc["terminal"].get("env_type").is_none());
    assert_eq!(doc["terminal"]["docker_env"]["VALUE"], "private_value");
    assert_eq!(doc["terminal"]["unrelated"], "keep");
    let next = home.cli(&[
        "docker",
        "--image",
        "team/shell:1",
        "--memory",
        "256",
        "--cpu",
        "1.5",
        "--persistent",
        "no",
        "--apply",
    ]);
    assert!(next.status.success(), "{next:?}");
    assert_eq!(home.doc()["terminal"]["cwd"], "/workspace");
    assert_eq!(home.doc()["terminal"]["container_cpu"], 1.5);
    assert_eq!(home.doc()["terminal"]["container_persistent"], false);
    assert!(home.cli(&["local", "--apply"]).status.success());
    assert_eq!(home.doc()["terminal"]["cwd"], home.0.to_str().unwrap());
    assert!(!home.0.join(".env").exists())
}
#[test]
fn invalid_setup_leaves_no_files() {
    let home = Home::new();
    for words in [
        &["ssh"][..],
        &["ssh", "--host", "bad host"],
        &["ssh", "--host", "ok", "--port", "0"],
        &["ssh", "--host", "ok", "--port", "65536"],
        &["ssh", "--host", "ok", "--user", "-x"],
        &["ssh", "--host", "ok", "--user", "x@y"],
        &["docker"],
        &["docker", "--image", "--flag"],
        &["docker", "--image", "/host/path"],
        &["docker", "--image", "name", "--cpu", "NaN"],
        &["docker", "--image", "demo", "--memory", "-1"],
        &["docker", "--image", "demo", "--persistent", "maybe"],
        &["local", "--timeout", "0"],
        &["local", "--timeout", "-1"],
        &["local", "--host", "example"],
        &["local", "--cwd", "a\nb"],
        &["local", "--apply", "--apply"],
        &["local", "--cwd", "a", "--cwd", "b"],
        &["local", "--image", "image"],
    ] {
        assert!(
            terminal_command(&home.0, &BackendRegistry::default(), words).is_err(),
            "{words:?}"
        )
    }
    assert_eq!(fs::read_dir(&home.0).unwrap().count(), 0);
}
#[test]
fn approval_and_changed_file_guard_the_same_profile() {
    let h = Home::new();
    let (r, _, _) = sandbox();
    assert!(save_terminal_setup(&h.0, &r, STUB_BACKEND, &json!({}), |_| false).is_err());
    assert!(!h.0.join("config.yaml").exists());
    let path = h.0.join("config.yaml");
    assert!(
        save_terminal_setup(&h.0, &r, STUB_BACKEND, &json!({}), |plan| {
            assert_eq!(plan.terminal["backend"], STUB_BACKEND);
            fs::write(&path, "model: concurrent\n").unwrap();
            true
        })
        .is_err()
    );
    assert_eq!(h.doc(), json!({"model":"concurrent"}));
    assert!(
        save_terminal_setup(&h.0, &r, STUB_BACKEND, &json!({}), |_| true)
            .unwrap()
            .changed
    );
    assert_eq!(h.doc()["terminal"]["backend"], STUB_BACKEND);
    assert_eq!(h.doc()["model"], "concurrent")
}
#[test]
fn setup_carriers_and_reserved_names() {
    let p = Path::new("/profile");
    let empty = json!({});
    let cfg = setup_terminal_backend(
        &empty,
        Some("ssh"),
        &json!({"ssh_host":"[::1]","ssh_port":2222,"ssh_user":"u"}),
        p,
        &[],
        |_| true,
    )
    .unwrap()
    .unwrap();
    assert_eq!(cfg.env_changes["TERMINAL_SSH_HOST"], "[::1]");
    assert_eq!(cfg.env_changes["TERMINAL_SSH_PORT"], "2222");
    assert_eq!(cfg.env_changes["TERMINAL_ENV"], "ssh");
    assert_eq!(cfg.env_changes["TERMINAL_CWD"], "~");
    assert!(
        setup_terminal_backend(&empty, Some("ssh"), &empty, p, &["ssh".into()], |_| true).is_err()
    );
    assert_eq!(
        boundary_facts("unknown", None, false, None)["availability"],
        "unknown"
    );
    assert!(task_env_type(&json!({"backend":"docker"}), &json!({"env_type":"ssh"})).is_err());
    assert_eq!(
        task_env_type(
            &json!({"backend":"docker"}),
            &json!({"env_type":"ssh","ssh_host":"a"})
        )
        .unwrap(),
        "ssh"
    );
    for v in ["Yes", "1", "TRUE", "on", "Y"] {
        assert!(parse_switch(v).unwrap())
    }
    for v in ["No", "0", "false", "off", "N"] {
        assert!(!parse_switch(v).unwrap())
    }
}
#[test]
fn typed_resolution_and_no_inherited_credentials() {
    let policy = profile(
        json!({"backend":"docker","docker_image":"registry.invalid:4000/group/image:1","container_cpu":1.25,"container_memory":768,"container_disk":2048,"container_persistent":false,"timeout":42}),
        false,
    );
    let caps = Capabilities::new("docker", Kind::Sandbox);
    let settings = resolve_settings(&policy, "a", &caps, None).unwrap();
    assert_eq!(settings.cwd, "/workspace");
    assert_eq!(
        settings.resources,
        Some(Resources {
            cpu: 1.25,
            memory_mb: 768,
            disk_mb: 2048,
            persistent: false
        })
    );
    assert_eq!(settings.timeout, Duration::from_secs(42));
    let ssh = profile(
        json!({"backend":"ssh","ssh_host":"node.invalid","cwd":"~/sub"}),
        false,
    );
    let caps = Capabilities::new("ssh", Kind::Transport);
    assert!(resolve_settings(&ssh, "a", &caps, None).is_err());
    let settings = resolve_settings(&ssh, "a", &caps, Some("/remote")).unwrap();
    assert_eq!(settings.cwd, "/remote/sub");
    assert_eq!(settings.ssh.unwrap().port, 22);
    let mut env = Env::new();
    let vars = apply_terminal_env(
        &mut env,
        &json!({"backend":"ssh","ssh_password":"secret","docker_env":{"TOKEN":"secret"}}),
        &Value::Null,
        true,
    );
    assert!(!vars.values.values().any(|v| v.contains("secret")));
    assert_eq!(KEYS.iter().filter(|s| s.ends_with("_image")).count(), 1)
}
#[test]
fn hosted_scope_and_task_must_match() {
    let (registry, p, profile) = sandbox();
    for wrong in [
        None,
        Some(SandboxIdentity::new("wrong", "alice", "agent").unwrap()),
        Some(SandboxIdentity::new("tenant", "alice", "wrong").unwrap()),
    ] {
        assert!(registry
            .prepare(
                &profile,
                "first",
                SessionRequest {
                    principal: wrong,
                    ..request()
                }
            )
            .is_err())
    }
    assert!(registry
        .prepare(
            &profile.bind_terminal_task(Some("second")),
            "first",
            request()
        )
        .is_err());
    let a = registry.prepare(&profile, "first", request()).unwrap();
    let (other, _, _) = sandbox();
    assert!(other.create_prepared(a).is_err());
    assert!(p.calls().unwrap().is_empty());
    let mut env = open(&registry, &profile);
    assert_eq!(env.backend(), STUB_BACKEND);
    assert_eq!(env.get_temp_dir(), "/tmp");
    for other in [
        ApprovalContext {
            requester_id: "bob".into(),
            ..ctx()
        },
        ApprovalContext {
            session_id: "wrong".into(),
            ..ctx()
        },
        ApprovalContext {
            session_key: "wrong".into(),
            ..ctx()
        },
    ] {
        assert!(env
            .execute(&other, &mut gate("allow"), "pwd", None, None, None)
            .is_err())
    }
    assert!(p.calls().unwrap().is_empty())
}
#[test]
fn lifecycle_reuses_only_matching_settings_and_owner() {
    let (registry, p, policy) = sandbox();
    let mut life = Lifecycle::default();
    for _ in 0..2 {
        let plan = registry.prepare(&policy, "first", request()).unwrap();
        let env = life.ensure_prepared(&registry, plan).unwrap();
        assert_eq!(env.settings().unwrap().task_id, "first")
    }
    let changed = registry
        .prepare(
            &policy,
            "first",
            SessionRequest {
                output_limit: 10,
                ..request()
            },
        )
        .unwrap();
    assert!(life.ensure_prepared(&registry, changed).is_err());
    let (other, _, _) = sandbox();
    let foreign = other.prepare(&policy, "first", request()).unwrap();
    assert!(life.ensure_prepared(&other, foreign).is_err());
    assert!(life.get_active_env("first", &scope(), None).is_none());
    assert!(!life
        .cleanup_vm("first", &scope(), Some(&principal()), false)
        .unwrap());
    assert!(life
        .cleanup_vm("first", &scope(), Some(&principal()), true)
        .unwrap());
    assert!(!life
        .cleanup_vm("first", &scope(), Some(&principal()), true)
        .unwrap());
    let calls = p.calls().unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].operation == Operation::Cleanup)
}

#[test]
fn precedence_across_five_layers() {
    let choices = ["", "local", "docker", "ssh", STUB_BACKEND, "missing"];
    let doc = |s: &str| {
        if s.is_empty() {
            json!({})
        } else {
            json!({"backend":s})
        }
    };
    let vars = |s: &str| {
        if s.is_empty() {
            Env::new()
        } else {
            Env::from([("TERMINAL_ENV".into(), s.into())])
        }
    };
    for index in 0..choices.len().pow(5) {
        let mut n = index;
        let layers: [_; 5] = std::array::from_fn(|_| {
            let value = choices[n % choices.len()];
            n /= choices.len();
            value
        });
        let [defaults, dotenv, overlay, file, managed] = layers;
        let expected = layers
            .into_iter()
            .rev()
            .find(|s| !s.is_empty())
            .unwrap_or("local");
        for hosted in [false, true] {
            let result = build_profile_terminal_scope(
                Path::new("/profile"),
                hosted.then(|| Owner::new("tenant", "agent").unwrap()),
                &doc(defaults),
                &vars(dotenv),
                &vars(overlay),
                &json!({"terminal":doc(file)}),
                &json!({"terminal":doc(managed)}),
            );
            if hosted && BUILTINS.contains(&expected) {
                assert!(result.is_err(), "{layers:?}");
                continue;
            }
            let policy = result.unwrap();
            assert_eq!(
                policy.terminal_env("TERMINAL_ENV", ""),
                expected,
                "{layers:?}"
            );
            assert_eq!(
                policy.terminal_env("TERMINAL_CWD", ""),
                match expected {
                    "local" => "/profile",
                    "docker" => "/workspace",
                    "ssh" => "~",
                    _ => "",
                }
            );
        }
    }
}
fn registered(choice: &str) -> (ToolRegistry, TerminalTool, Arc<RecordingSandboxProvider>) {
    let (r, p, profile) = sandbox();
    let tool = TerminalTool::new(open(&r, &profile), gate(choice)).unwrap();
    let mut tools = ToolRegistry::default();
    tool.register(&mut tools).unwrap();
    (tools, tool, p)
}
fn dispatch(
    tools: &mut ToolRegistry,
    context: &ApprovalContext,
    choice: &str,
    args: Value,
) -> Value {
    let defs = get_tool_definitions(tools, &ctx(), &BuildOptions::default(), &()).unwrap();
    serde_json::from_str(&tools.dispatch(
        context,
        Some(&mut gate(choice)),
        &defs.selection,
        "terminal",
        &args,
    ))
    .unwrap()
}
#[test]
fn dispatch_checks_both_decisions_and_owner() {
    for inner in ["deny", "allow"] {
        let (mut tools, _, p) = registered(inner);
        for outer in ["deny", "allow"] {
            for field in ["session_key", "session_id", "requester_id", "valid"] {
                let mut context = ctx();
                match field {
                    "session_key" => context.session_key = "other".into(),
                    "session_id" => context.session_id = "other".into(),
                    "requester_id" => context.requester_id = "other".into(),
                    _ => (),
                }
                let before = p.calls().unwrap().len();
                let answer = dispatch(&mut tools, &context, outer, json!({"command":"pwd"}));
                let allowed = field == "valid" && inner == "allow" && outer == "allow";
                assert_eq!(answer["exit_code"] == 0, allowed, "{answer}");
                assert_eq!(p.calls().unwrap().len(), before + usize::from(allowed));
            }
        }
    }
}
#[test]
fn dispatch_background_owned_by_session() {
    let (mut tools, tool, p) = registered("allow");
    let start = dispatch(
        &mut tools,
        &ctx(),
        "allow",
        json!({"command":"server","background":true}),
    );
    let id = start["process_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{start}"));
    assert!(tool.poll(&ctx(), id, Duration::ZERO).unwrap().running);
    for foreign in [
        ApprovalContext {
            session_id: "x".into(),
            ..ctx()
        },
        ApprovalContext {
            requester_id: "bob".into(),
            ..ctx()
        },
    ] {
        assert!(tool.poll(&foreign, id, Duration::ZERO).is_err());
        assert!(tool.stop(&foreign, id, true).is_err());
    }
    assert!(tool.stop(&ctx(), id, false).unwrap());
    assert!(tool.poll(&ctx(), id, Duration::ZERO).is_err());
    assert!(p.calls().unwrap()[0].operation == Operation::Service);
}
#[test]
fn round_routes_authenticated_call() {
    struct Script(bool);
    impl amateras_agent::Provider for Script {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            if std::mem::replace(&mut self.0, true) {
                Ok(json!({"role":"assistant","content":"done"}))
            } else {
                Ok(
                    json!({"role":"assistant","tool_calls":[{"type":"function","id":"first","function":{"name":"terminal","arguments":"{\"command\":\"pwd\"}"}}]}),
                )
            }
        }
    }
    let (tools, _, p) = registered("allow");
    let mut agent = Agent::default();
    agent.set_registered_tools(Some(
        RegisteredTools::new(
            tools,
            ctx(),
            gate("allow"),
            BuildOptions::default(),
            Path::new(env!("CARGO_MANIFEST_DIR")),
        )
        .unwrap(),
    ));
    assert_eq!(agent.turn("go", &mut Script(false), 2).unwrap(), "done");
    let body: Value =
        serde_json::from_str(agent.history()[2]["content"].as_str().unwrap()).unwrap();
    assert_eq!(body["exit_code"], 0, "{body}");
    assert!(p.calls().unwrap()[0].operation == Operation::Launch)
}
#[test]
fn arguments_and_deadlines() {
    for s in [
        "relative", "~", "/a;b", "/a\n", "/$(pwd)", "/a|b", "/a&&b", "/a\0",
    ] {
        assert!(validate_workdir(s).is_err())
    }
    for args in [
        json!(null),
        json!({"command":" "}),
        json!({"command":"x","background":1}),
        json!({"command":"x","timeout":0}),
        json!({"command":"x","env":{}}),
        json!({"command":"x","timeout":1.2}),
        json!({"command":"x".repeat(131073)}),
    ] {
        assert!(Plan::parse(&args, Duration::from_secs(1), true).is_err())
    }
    for limit in [1, 599, 600, 601, 3600] {
        for seconds in [1, 599, 600, 601, 3600] {
            for streams in [true, false] {
                for background in [true, false] {
                    let args = json!({"command":"pwd","timeout":seconds,"background":background,"workdir":"/日本語 dir"});
                    assert_eq!(
                        Plan::parse(&args, Duration::from_secs(limit), streams).is_ok(),
                        seconds <= limit && if background { streams } else { seconds <= 600 }
                    );
                }
            }
        }
    }
}
#[test]
fn results_distinguish_exit_and_interrupt() {
    for code in [-9, 137, -11, 139, -15, 143] {
        assert!(exit_code_meaning("cmd", code).unwrap().starts_with("SIG"))
    }
    assert_eq!(exit_code_meaning("grep x | cat", 1), None);
    for (name, code) in [
        ("grep", 1),
        ("/usr/bin/diff", 1),
        ("test", 1),
        ("curl", 28),
        ("git", 1),
    ] {
        for (interrupted, timed_out) in [(true, false), (false, true), (false, false)] {
            let value = foreground(
                name,
                amateras_agent::terminal_backends::environment::CommandResult {
                    output: "out".into(),
                    returncode: code,
                    interrupted,
                    timed_out,
                    cwd: Some("/new".into()),
                    pipeline_status: Some(vec![code]),
                    cut: None,
                    output_total_chars: 3,
                },
            );
            assert_eq!(
                value["exit_code_meaning"].is_string(),
                !interrupted && !timed_out
            );
            assert_eq!(value["cwd"], "/new");
            assert_eq!(value["exit_code"], code)
        }
    }
}

struct Host;
struct Child(Scope, AtomicBool);
impl ProcessHandle for Child {
    fn scope(&self) -> &Scope {
        &self.0
    }
    fn poll(&self, _: Duration) -> TerminalResult<Poll> {
        self.terminate(false);
        Ok(Poll {
            scrubbed_output: "recorded".into(),
            exit_code: Some(0),
            cwd: None,
            pipeline_status: None,
        })
    }
    fn is_running(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }
    fn terminate(&self, _: bool) {
        self.1.store(false, Ordering::Relaxed)
    }
}
impl ExecutionHost for Host {
    fn current(&self, s: &Scope) -> bool {
        *s == scope()
    }
    fn spawn(&self, launch: ApprovedLaunch<'_>) -> TerminalResult<Arc<dyn ProcessHandle>> {
        assert_eq!(
            launch.request().environment.values(),
            &Env::from([("TERM".into(), "xterm".into())])
        );
        assert_eq!(launch.request().timeout, Duration::from_secs(20));
        Ok(Arc::new(Child(
            launch.scope().clone(),
            AtomicBool::new(true),
        )))
    }
}
struct Adapter {
    label: &'static str,
    kind: Kind,
    bindings: Mutex<Vec<Settings>>,
    ready: AtomicBool,
    changed: AtomicBool,
}
fn adapter(label: &'static str, kind: Kind) -> Arc<Adapter> {
    Arc::new(Adapter {
        label,
        kind,
        bindings: Mutex::new(vec![]),
        ready: AtomicBool::new(true),
        changed: AtomicBool::new(false),
    })
}
impl Provider for Adapter {
    fn name(&self) -> &str {
        self.label
    }
    fn kind(&self) -> Kind {
        self.kind
    }
    fn uses_host_filesystem(&self) -> bool {
        self.kind == Kind::Local
    }
    fn available(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }
    fn capabilities(&self) -> Capabilities {
        let mut caps = Capabilities::new(self.name(), self.kind);
        caps.strip_env_keys.insert("LANG".into());
        caps.supports_streams = self.changed.load(Ordering::Relaxed);
        caps
    }
    fn check_requirements(&self, settings: &Settings) -> TerminalResult<()> {
        if settings.task_id == "blocked" {
            return Err("missing requirement");
        }
        Ok(())
    }
    fn bind_configured(&self, request: Binding<'_>) -> TerminalResult<Opening> {
        self.bindings.lock().unwrap().push(request.settings.clone());
        Ok(Opening {
            scope: request.scope.clone(),
            identity: None,
            kind: self.kind,
            host: Arc::new(Host),
            scratch: "/scratch".into(),
            persistent: false,
        })
    }
    fn bind(&self, _: &Scope, _: Option<&SandboxIdentity>) -> TerminalResult<Opening> {
        Err("requires settings")
    }
    fn cleanup(&self, _: &Scope, _: bool) -> TerminalResult<()> {
        Ok(())
    }
    fn setup_instructions(&self) -> Vec<String> {
        vec!["configure host".into()]
    }
    fn post_setup(&self, ui: &mut dyn SetupUi) -> TerminalResult<()> {
        if ui.confirm("show instructions") {
            ui.message("confirmed")
        }
        Ok(())
    }
    fn doctor_checks(&self) -> Vec<Check> {
        vec![Check::availability("adapter", self.available())]
    }
}
#[test]
fn provider_binding_and_environment_filter() {
    for (name, kind) in [
        ("local", Kind::Local),
        ("ssh", Kind::Transport),
        ("docker", Kind::Sandbox),
        ("extension", Kind::Sandbox),
    ] {
        let mut r = BackendRegistry::default();
        let p = adapter(name, kind);
        r.register(p.clone()).unwrap();
        assert!(r.register(p.clone()).is_err());
        let doc = profile(
            json!({"backend":name,"ssh_host":"test.invalid","docker_image":"demo:1","timeout":20}),
            false,
        );
        let req = || SessionRequest {
            principal: None,
            remote_home: Some("/remote".into()),
            environment: SessionEnv::new(&Env::from([
                ("TERM".into(), "xterm".into()),
                ("LANG".into(), "C".into()),
            ]))
            .unwrap(),
            ..request()
        };
        assert!(r.prepare(&doc, "blocked", req()).is_err());
        let plan = r.prepare(&doc, "accepted", req()).unwrap();
        assert!(p.bindings.lock().unwrap().is_empty());
        let mut env = r.create_prepared(plan).unwrap();
        let captured = p.bindings.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].ssh.is_some(), name == "ssh");
        assert_eq!(captured[0].resources.is_some(), kind == Kind::Sandbox);
        assert_eq!(captured[0].image.is_some(), name == "docker");
        assert!(!env.supports_streams());
        assert!(env
            .start_service(&ctx(), &mut gate("allow"), "s", &["cmd".into()], None)
            .is_err());
        let out = env
            .run_in(
                &ctx(),
                &mut gate("allow"),
                &["echo".into(), "abc def".into()],
                None,
                None,
            )
            .unwrap();
        assert_eq!(out.output, "recorded");
    }
}
#[test]
fn provider_diagnostics_and_drift() {
    struct Ui(Vec<String>);
    impl SetupUi for Ui {
        fn message(&mut self, text: &str) {
            self.0.push(text.into())
        }
        fn confirm(&mut self, _: &str) -> bool {
            true
        }
    }
    let mut r = BackendRegistry::default();
    for name in [
        "ssh", "local", "docker", "Bad", "../x", "a..b", "a.", "0", "foo\n",
    ] {
        assert!(r
            .register_terminal_environment_provider(adapter(name, Kind::Sandbox))
            .is_err())
    }
    let p = adapter("custom", Kind::Sandbox);
    r.register_terminal_environment_provider(p.clone()).unwrap();
    assert_eq!(r.plugin_names(), vec!["custom"]);
    assert_eq!(r.probe("custom").unwrap().status, Status::Ready);
    assert_eq!(r.doctor_checks("custom").unwrap()[0].status, Status::Ready);
    assert_eq!(r.setup_instructions("custom").unwrap(), ["configure host"]);
    let mut ui = Ui(vec![]);
    r.post_setup("custom", &mut ui).unwrap();
    assert_eq!(ui.0, ["confirmed"]);
    p.ready.store(false, Ordering::Relaxed);
    assert!(r.check("custom", false).is_err());
    p.changed.store(true, Ordering::Relaxed);
    assert!(r.probe("custom").is_err());
    assert!(p.bindings.lock().unwrap().is_empty());
}
#[test]
fn provider_home_never_expands_to_host() {
    for name in ["ssh", "docker", "extension", "local"] {
        let mut vars = Env::from([("HOME".into(), "/private-home".into())]);
        apply_terminal_env(
            &mut vars,
            &json!({"backend":name,"cwd":"~/sub"}),
            &json!({}),
            true,
        );
        assert_eq!(
            vars["TERMINAL_CWD"],
            if name == "local" {
                "/private-home/sub"
            } else {
                "~/sub"
            }
        );
    }
}
#[test]
fn provider_idle_sweep_expires_unpolled_service() {
    let (r, _, _) = sandbox();
    let doc = profile(json!({"backend":STUB_BACKEND,"timeout":1}), true);
    let mut life = Lifecycle::default();
    let env = life
        .ensure_prepared(&r, r.prepare(&doc, "one", request()).unwrap())
        .unwrap();
    env.start_service(
        &ctx(),
        &mut gate("allow"),
        "worker",
        &["sleep".into()],
        None,
    )
    .unwrap();
    assert_eq!(env.active_services(), 1);
    std::thread::sleep(Duration::from_secs(1));
    assert!(life
        .cleanup_inactive_envs(Duration::from_secs(300))
        .is_empty());
    let env = life
        .get_active_env("one", &scope(), Some(&principal()))
        .unwrap();
    let result = env.poll_service(&ctx(), "worker", Duration::ZERO).unwrap();
    assert_eq!(result.returncode, Some(124));
    assert!(result.timed_out && !result.running)
}

use amateras_agent::{
    agent::terminal_env_registry::{Flag, ProfileRegistries},
    hermes_cli::bang_shell::*,
    tools::{
        terminal_hints::{annotate_failure, annotate_masked_success},
        terminal_tool_background::{control, register_process_tool},
    },
};
fn interactive() -> ApprovalContext {
    ApprovalContext {
        interactive: true,
        approver_present: true,
        ..ctx()
    }
}
fn local_request() -> SessionRequest {
    SessionRequest {
        principal: None,
        environment: SessionEnv::new(&Env::from([
            ("TERM".into(), "xterm".into()),
            ("LANG".into(), "C".into()),
        ]))
        .unwrap(),
        ..request()
    }
}
#[test]
fn extra_registry_isolates_profile_names() {
    let mut r = ProfileRegistries::default();
    let a = Path::new("/profile");
    let b = Path::new("/other");
    for invalid in ["relative", "/profile/../other"] {
        assert!(r
            .install(Path::new(invalid), BackendRegistry::default())
            .is_err())
    }
    for home in [a, b] {
        r.install(home, BackendRegistry::default()).unwrap();
        assert!(r.install(home, BackendRegistry::default()).is_err())
    }
    let one = adapter("shared", Kind::Shell);
    let two = adapter("shared", Kind::Sandbox);
    r.register_plugin(a, one.clone()).unwrap();
    r.register_plugin(b, two.clone()).unwrap();
    r.register_plugin(b, adapter("another", Kind::Shell))
        .unwrap();
    assert_eq!(r.plugin_backend_names(a), ["shared"]);
    assert_eq!(r.plugin_backend_names(b), ["another", "shared"]);
    assert!(r.provider_flag(b, " SHARED ", Flag::Container, false));
    assert!(!r.provider_flag(a, "shared", Flag::Container, true));
    assert!(r.provider_flag(a, "unknown", Flag::Streams, true));
    assert_eq!(r.strip_env_keys().len(), 1);
    let policy = profile(json!({"backend":"shared","timeout":20}), false);
    let mut env = r.open(&policy, "first", local_request()).unwrap();
    assert_eq!(one.bindings.lock().unwrap().len(), 1);
    assert!(two.bindings.lock().unwrap().is_empty());
    assert!(run_bang_command("!pwd", &interactive(), &mut gate("allow"), &mut env).is_err());
    r.remove(a).unwrap();
    assert!(r.open(&policy, "first", local_request()).is_err());
}
#[test]
fn extra_bang_requires_local_person() {
    assert!(!is_bang_command("fix!"));
    assert_eq!(parse_bang_command("  !! "), Some("!"));
    assert_eq!(parse_bang_command("!   "), Some(""));
    assert_eq!(parse_bang_command(" !  ls -a "), Some("ls -a"));
    let mut r = BackendRegistry::default();
    r.register(adapter("local", Kind::Local)).unwrap();
    let policy = profile(json!({"backend":"local","timeout":20}), false);
    let mut env = r
        .create_prepared(r.prepare(&policy, "first", local_request()).unwrap())
        .unwrap();
    assert!(
        run_bang_command("hi!", &ctx(), &mut gate("allow"), &mut env)
            .unwrap()
            .is_none()
    );
    for bits in 0..128 {
        let mut c = interactive();
        c.interactive = bits & 1 == 0;
        c.approver_present = bits & 2 == 0;
        c.cron = bits & 4 != 0;
        c.single_query = bits & 8 != 0;
        if bits & 16 != 0 {
            c.platform = "api_server".into()
        }
        if bits & 32 != 0 {
            c.surface = "gateway".into()
        }
        if bits & 64 != 0 {
            c.origin = "process_notification".into()
        }
        assert_eq!(bang_shell_enabled(&c), bits == 0);
        assert_eq!(
            run_bang_command("!pwd", &c, &mut gate("allow"), &mut env).is_ok(),
            bits == 0
        )
    }
    assert!(run_bang_command("!pwd", &interactive(), &mut gate("deny"), &mut env).is_err());
}
#[test]
fn extra_diagnostic_windows() {
    for (code, text) in [
        (1, "Unknown JSON field: secret"),
        (1, "CONFLICT secret"),
        (126, "cd: secret: Permission denied"),
        (127, "command not found"),
        (137, ""),
        (1, "No space left on device"),
        (1, "No module named secret"),
        (1, "Address already in use"),
    ] {
        assert!(!annotate_failure(code, text).unwrap().contains("secret"));
        assert!(annotate_failure(0, text).is_none());
    }
    let text = format!("{}error: could not compile secret", "環".repeat(8000));
    for command in [
        "cargo build || true",
        "envcmd | tail -10",
        "cargo test | tee log",
    ] {
        assert!(!annotate_masked_success(command, &text)
            .unwrap()
            .contains("secret"))
    }
    for command in ["cargo build", "X=1 /bin/cat log | tail", "rg error || true"] {
        assert!(annotate_masked_success(command, &text).is_none())
    }
    assert!(annotate_masked_success("cargo test | head", "0 failed").is_none());
}
#[test]
fn extra_process_requires_owner_and_approval() {
    let (mut tools, tool, _) = registered("allow");
    register_process_tool(&tool, &mut tools).unwrap();
    assert!(register_process_tool(&tool, &mut tools).is_err());
    assert!(tools.get_entry("process_manage", "elsewhere").is_none());
    let start = dispatch(
        &mut tools,
        &ctx(),
        "allow",
        json!({"command":"server","background":true}),
    );
    let id = &start["process_id"];
    let defs = get_tool_definitions(&mut tools, &ctx(), &BuildOptions::default(), &()).unwrap();
    let kill = json!({"process_id":id,"action":"kill"});
    let denied = tools.dispatch(
        &ctx(),
        Some(&mut gate("deny")),
        &defs.selection,
        "process_manage",
        &kill,
    );
    assert!(!denied.contains("termination_requested"));
    let other = ApprovalContext {
        requester_id: "mallory".into(),
        ..ctx()
    };
    assert!(control(&tool, &other, &kill).is_err());
    for args in [
        json!({"action":"wait","timeout":11,"process_id":id}),
        json!({"action":"kill","timeout":1,"process_id":id}),
        json!({"action":"write","process_id":id}),
        json!({"action":"poll","process_id":id,"command":"x"}),
    ] {
        assert!(control(&tool, &ctx(), &args).is_err())
    }
    for action in ["poll", "wait"] {
        let v = control(&tool, &ctx(), &json!({"process_id":id,"action":action})).unwrap();
        assert_eq!(v["status"], "running");
    }
    let mut permit = ScopedGate::new(
        "active",
        &json!({"tools":{"process_manage":"allow"}}),
        |_, _, _| Choice::Deny,
    )
    .unwrap();
    let answer = tools.dispatch(
        &ctx(),
        Some(&mut permit),
        &defs.selection,
        "process_manage",
        &kill,
    );
    assert!(answer.contains("termination_requested"), "{answer}");
    assert!(control(&tool, &ctx(), &kill).is_err())
}

#[test]
fn workspace_uses_prepared_provider_and_task() {
    let (r, _, profile) = sandbox();
    let plan = r
        .prepare(
            &profile,
            "first",
            SessionRequest {
                remote_home: Some("/sandbox".into()),
                ..request()
            },
        )
        .unwrap();
    let paths = r.workspace_paths(&plan).unwrap();
    assert_eq!(paths.container_backend_for_task(), Some(STUB_BACKEND));
    assert_eq!(
        paths.resolve_path_for_task("~/log").unwrap(),
        "/sandbox/log"
    );
    assert_eq!(
        paths.resolve_path_for_task("log").unwrap(),
        format!("{}/log", plan.settings().cwd)
    );
    let (other, _, _) = sandbox();
    assert!(other.workspace_paths(&plan).is_err());
    assert!(r
        .prepare(
            &profile,
            "first",
            SessionRequest {
                remote_home: Some("/user/../tmp".into()),
                ..request()
            }
        )
        .is_err());
}
#[test]
fn workspace_switch_never_inherits_old_cwd() {
    let backends = ["local", "ssh", "docker", STUB_BACKEND];
    for old in backends {
        for name in backends {
            for layer in 0..4 {
                for explicit in [false, true] {
                    let mut vars = Env::from([("TERMINAL_ENV".into(), name.into())]);
                    let mut doc = json!({"terminal":{"backend":name}});
                    if explicit {
                        vars.insert("TERMINAL_CWD".into(), "/next".into());
                        doc["terminal"]["cwd"] = json!("/next")
                    }
                    let env = |i| if i == layer { vars.clone() } else { Env::new() };
                    let config = |i| if i == layer { doc.clone() } else { json!({}) };
                    let s = build_profile_terminal_scope(
                        Path::new("/profile"),
                        None,
                        &json!({"backend":old,"cwd":"/old"}),
                        &env(0),
                        &env(1),
                        &config(2),
                        &config(3),
                    )
                    .unwrap();
                    let fallback = match name {
                        "local" => "/profile",
                        "docker" => "/workspace",
                        "ssh" => "~",
                        _ => "",
                    };
                    assert_eq!(
                        s.terminal_env("TERMINAL_CWD", ""),
                        if explicit {
                            "/next"
                        } else if old == name {
                            "/old"
                        } else {
                            fallback
                        },
                        "{old} to {name} at layer {layer}"
                    );
                }
            }
        }
    }
}
