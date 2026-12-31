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
