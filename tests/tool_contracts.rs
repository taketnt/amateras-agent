use amateras_agent::{
    approval::context::{ApprovalContext, ScopedGate},
    tools::{
        registry::ToolRegistry,
        schemas::{contracts, get_tool_definitions, BuildOptions, ContractOptions},
    },
};
use serde_json::json;
fn options() -> ContractOptions {
    ContractOptions {
        user: true,
        memory: true,
        max_children: 1,
        independent_completions: true,
    }
}
#[test]
fn catalog_all_contracts_register_only_in_one_session() {
    let mut registry = ToolRegistry::default();
    let catalog = contracts(options());
    assert_eq!(catalog.len(), 44);
    for (name, c) in &catalog {
        assert_eq!(c.schema()["name"], *name);
        assert!(!c.group().is_empty());
        assert!(!c.accepts(&json!([])));
        c.register(&mut registry, "one", |_, _| panic!()).unwrap();
        assert_eq!(
            registry.definition_for(name, "one").unwrap()["function"],
            *c.schema()
        );
        assert!(registry.definition_for(name, "two").is_none());
        assert!(c.register(&mut registry, "one", |_, _| panic!()).is_err());
    }
}
#[test]
fn catalog_snapshot() {
    let off = contracts(Default::default());
    assert!(!off.contains_key("memory"));
    assert!(!off.contains_key("delegate_task"));
    let mut o = options();
    o.memory = false;
    let c = contracts(o);
    assert_eq!(
        c["memory"].schema()["parameters"]["properties"]["target"]["enum"],
        json!(["user"])
    );
    assert!(!c["memory"].accepts(&json!({"target":"memory","operations":[]})));
    assert!(!c["delegate_task"].accepts(&json!({"tasks":[{"goal":"x"}]})));
    assert!(c["delegate_task"].accepts(&json!({"tasks":[{"goal":"x","group":"a"}]})));
    assert!(!c["delegate_task"]
        .accepts(&json!({"tasks":[{"goal":"x","group":"a"},{"goal":"y","group":"a"}]})));
    o.independent_completions = false;
    assert!(!contracts(o)["delegate_task"].accepts(&json!({"tasks":[{"goal":"x","group":"a"}]})));
}
#[test]
fn catalog_nested_args() {
    let c = contracts(options());
    assert!(c["clarify"].accepts(&json!({"questions":[{"question":"x","choices":["A","B"]}]})));
    assert!(!c["clarify"].accepts(&json!({"questions":[{"choices":["A"]}]})));
    assert!(!c["clarify"].accepts(&json!({"questions":[{"question":"x","choices":["A",42]}]})));
    assert!(c["kanban_list"].accepts(&json!({"limit":200,"board":"work"})));
    assert!(!c["kanban_list"].accepts(&json!({"limit":201})));
    assert!(!c["kanban_list"].accepts(&json!({"limit":1.1})));
    assert!(!c["desktop_project"].accepts(&json!({"action":"delete"})));
}
#[test]
fn catalog_disjoint_operations() {
    let c = contracts(options());
    let tool = &c["skill_manage"];
    let key = tool.schema()["parameters"]["required"][0].as_str().unwrap();
    assert!(tool.accepts(&json!({(key):[{"name":"abc","action":"create","content":"x"}]})));
    assert!(!tool.accepts(&json!({(key):[{"name":"abc","action":"delete","content":"x"}]})));
}
#[test]
fn dispatch_only_after_approval_and_validation() {
    let mut registry = ToolRegistry::default();
    let ctx = ApprovalContext {
        session_key: "one".into(),
        ..Default::default()
    };
    let catalog = contracts(options());
    catalog["clarify"]
        .register(&mut registry, "one", |cx, args| {
            assert_eq!(cx.session_key, "one");
            assert_eq!(args["questions"][0]["question"], "ok");
            "called".into()
        })
        .unwrap();
    let mut o = BuildOptions::default();
    o.selection.enabled = Some(["clarify".to_string()].into());
    let defs = get_tool_definitions(&mut registry, &ctx, &o, &()).unwrap();
    assert_eq!(defs.tools.len(), 1);
    let good = json!({"questions":[{"question":"ok"}]});
    assert_ne!(
        registry.dispatch(&ctx, None, &defs.selection, "clarify", &good),
        "called"
    );
    let mut gate = ScopedGate::new(
        "one",
        &json!({"tools":{"clarify":"allow"}}),
        |_, _, _| panic!(),
    )
    .unwrap();
    assert_ne!(
        registry.dispatch(
            &ctx,
            Some(&mut gate),
            &defs.selection,
            "clarify",
            &json!({"questions":[{}]})
        ),
        "called"
    );
    assert_eq!(
        registry.dispatch(&ctx, Some(&mut gate), &defs.selection, "clarify", &good),
        "called"
    );
}

#[test]
fn registration_metadata_stays_private() {
    let catalog = contracts(options());
    let mut registry = ToolRegistry::default();
    for (name, contract) in &catalog {
        let info = contract.registration();
        assert_eq!(name, info.name);
        assert!(!info.icon.is_empty());
        contract
            .register(&mut registry, "session", |_, _| panic!())
            .unwrap();
        let entry = registry.get_entry(name, "session").unwrap();
        assert_eq!(entry.emoji, info.icon);
        assert_eq!(entry.registration.unwrap().name, name);
        assert!(entry.schema.get("compatibility").is_none());
        assert!(entry.schema.get("handler_checked").is_none());
    }
    assert_eq!(
        registry
            .get_entry("execute_code", "session")
            .unwrap()
            .max_result_size_chars,
        Some(100000)
    );
    assert_eq!(catalog["video_analyze"].registration().icon, "🎬");
    assert_eq!(catalog["vision_analyze"].registration().icon, "👁️");
    assert_eq!(
        catalog["clarify"].registration().handler_checked,
        ["questions"]
    );
    assert!(!catalog["image_generate"].registration().asynchronous);
    assert!(catalog["vision_analyze"].registration().asynchronous);
}
#[test]
fn registration_deadline() {
    let mut registry = ToolRegistry::default();
    contracts(options())["process_manage"]
        .register(&mut registry, "one", |_, _| panic!())
        .unwrap();
    let request = json!({"action":"wait","timeout":1});
    let expected =
        amateras_agent::terminal_backends::process_registry_wait::process_deadline_floor(&request)
            .map(std::time::Duration::from_secs_f64);
    assert_eq!(
        registry.get_deadline_floor("process_manage", "one", &request),
        expected
    );
    assert_eq!(
        registry.get_deadline_floor("process_manage", "two", &request),
        None
    );
    assert_eq!(
        registry.get_deadline_floor("process_manage", "one", &json!({"action":"poll"})),
        None
    );
}
#[test]
fn registration_compatibility_not_authorization() {
    let catalog = contracts(options());
    let contract = &catalog["execute_code"];
    let alias = json!({"command":"echo sample"});
    assert!(contract.compatibility_keys(&alias).contains("command"));
    assert!(!contract.accepts(&alias));
    assert!(contract
        .compatibility_keys(&json!({"unknown":true}))
        .is_empty());
}
#[test]
fn board_worker_and_delegate_scope() {
    let mut registry = ToolRegistry::default();
    let ctx = ApprovalContext {
        session_key: "one".into(),
        ..Default::default()
    };
    for contract in contracts(options())
        .values()
        .filter(|c| c.group() == "kanban")
    {
        contract
            .register(&mut registry, "one", |_, _| panic!())
            .unwrap();
    }
    let mut o = BuildOptions::default();
    o.selection.enabled = Some(["kanban".to_owned()].into());
    let mut names = |opts: &BuildOptions| {
        get_tool_definitions(&mut registry, &ctx, opts, &())
            .unwrap()
            .selection
            .names()
    };
    assert!(names(&o).contains("kanban_list"));
    o.dispatcher_worker = true;
    let worker = names(&o);
    assert!(worker.contains("kanban_heartbeat"));
    for key in [
        "kanban_list",
        "kanban_unblock",
        "kanban_complete",
        "kanban_block",
        "kanban_request_review",
    ] {
        assert!(!worker.contains(key))
    }
    o.board_task.task = "A".into();
    o.board_task.run_id = Some(3);
    assert!(names(&o).contains("kanban_complete"));
    o.delegated_child = true;
    assert!(names(&o).is_empty());
}
#[test]
fn board_discovery_cannot_override_explicit_selection() {
    use amateras_agent::tools::{kanban_tools::Access, kanban_toolset_context::Selection};
    let scope = Selection::default();
    assert_eq!(
        Access::resolve(false, false, scope, false, true),
        Access::Board
    );
    scope.scoped_kanban_toolset_selection(Some(&["other"]), |explicit| {
        assert_eq!(
            Access::resolve(false, false, explicit, false, true),
            Access::Hidden
        );
        assert_eq!(
            Access::resolve(false, false, explicit, true, false),
            Access::Board
        );
    });
    assert!(Access::Worker
        .check_run("kanban_schedule", Some(0))
        .is_err());
    assert!(Access::Worker.check_run("kanban_attach", None).is_ok());
}

#[test]
fn task_scope_inheritance() {
    use amateras_agent::agent::delegation_context::DelegationContext;
    let env = [
        ("AMATERAS_KANBAN_TASK".into(), "A".into()),
        ("AMATERAS_KANBAN_RUN_ID".into(), "8".into()),
    ]
    .into();
    let parent = DelegationContext::default();
    let opts = BuildOptions::default().with_dispatch_context(&parent, &env);
    assert_eq!(opts.board_task.run_id, Some(8));
    let mut args = json!({});
    opts.board_task
        .resolve_target("kanban_complete", &mut args)
        .unwrap();
    assert_eq!(args["task_id"], "A");
    assert!(opts
        .board_task
        .resolve_target("kanban_block", &mut json!({"task_id":"B"}))
        .is_err());
    assert!(opts
        .board_task
        .resolve_target("kanban_comment", &mut json!({"task_id":"B"}))
        .is_ok());
    let cron =
        BuildOptions::default().with_dispatch_context(&parent.non_dispatcher_owned_context(), &env);
    assert!(cron
        .board_task
        .resolve_target("kanban_complete", &mut args)
        .is_err());
    let child = BuildOptions::default()
        .with_dispatch_context(&parent.delegated_child_context("sub", None), &env);
    assert!(child.delegated_child && !child.dispatcher_worker);
}
#[test]
fn task_scope_dispatch() {
    let mut registry = ToolRegistry::default();
    let ctx = ApprovalContext {
        session_key: "one".into(),
        ..Default::default()
    };
    let name = "kanban_heartbeat";
    contracts(options())[name]
        .register(&mut registry, "one", |_, args| args["task_id"].to_string())
        .unwrap();
    let mut opts = BuildOptions::default();
    opts.board_task.task = "A".into();
    opts.board_task.owned = true;
    let defs = get_tool_definitions(&mut registry, &ctx, &opts, &()).unwrap();
    let mut gate = ScopedGate::new(
        "one",
        &json!({"tools":{"kanban_heartbeat":"allow"}}),
        |_, _, _| panic!(),
    )
    .unwrap();
    let denied = registry.dispatch(
        &ctx,
        Some(&mut gate),
        &defs.selection,
        name,
        &json!({"task_id":"B"}),
    );
    assert!(denied.contains("worker task mismatch"), "{denied}");
    let accepted = registry.dispatch(&ctx, Some(&mut gate), &defs.selection, name, &json!({}));
    assert_eq!(accepted, json!("A").to_string());
}
