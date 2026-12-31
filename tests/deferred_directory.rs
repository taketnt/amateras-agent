use amateras_agent::{
    approval::context::ApprovalContext,
    tools::{
        deferral::*,
        registry::{Names, Owner, ToolEntry, ToolRegistry},
        schemas::{get_tool_definitions, BuildOptions, Definitions},
        tool_labels::labels_for_call,
        tool_search_catalog::{build_catalog, resolve_with_loaded, source_summary, Scope},
    },
};
use serde_json::{json, Value};
fn cfg() -> ToolSearchConfig {
    ToolSearchConfig::from_raw(&Value::Null)
}
fn plugin(name: &str, group: &str, desc: &str) -> ToolEntry {
    ToolEntry::new(
        name,
        group,
        json!({"description":desc,"parameters":{"type":"object","properties":{"tag":{"type":"string"}},"required":["tag"],"additionalProperties":false}}),
        Owner::Plugin(group.into()),
        |_| panic!("directory must never dispatch"),
    )
}
fn builtin(name: &str) -> ToolEntry {
    let mut e = plugin(name, "web", "Search web pages");
    e.owner = Owner::Builtin;
    e
}
fn collection() -> Vec<ToolEntry> {
    vec![
        plugin("find_notes", "notebook", "Find notes by tag. SECRET"),
        plugin("create_note", "notebook", "Create a note."),
        plugin("export_sheet", "tables", "Export a spreadsheet."),
        builtin("web_search"),
    ]
}
struct Directory {
    r: ToolRegistry,
    ctx: ApprovalContext,
    defs: Definitions,
    denied: Names,
}
fn mask(s: &str) -> Option<String> {
    Some(s.replace("SECRET", "***"))
}
impl Directory {
    fn new(entries: Vec<ToolEntry>) -> Self {
        let mut r = ToolRegistry::default();
        let ctx = ApprovalContext {
            session_key: "one".into(),
            turn_id: "turn".into(),
            requester_id: "a".into(),
            platform: "cli".into(),
            ..Default::default()
        };
        for e in entries {
            r.register(None, e, false).unwrap()
        }
        let defs = get_tool_definitions(&mut r, &ctx, &BuildOptions::default(), &()).unwrap();
        Self {
            r,
            ctx,
            defs,
            denied: Names::new(),
        }
    }
    fn scope<T>(&self, call: impl FnOnce(&Scope<'_>) -> T) -> T {
        call(&Scope {
            ctx: &self.ctx,
            registry: &self.r,
            selection: &self.defs.selection,
            visible: &|_, n| !self.denied.contains(n),
            preview: &mask,
        })
    }
    fn search(&self, args: Value, ledger: &mut SearchLedger) -> Result<Value, &'static str> {
        self.scope(|s| dispatch_tool_search(s, &cfg(), &args, ledger))
    }
    fn query(&self, q: &str) -> Value {
        self.search(json!({"queries":q}), &mut SearchLedger::default())
            .unwrap()
    }
    fn describe(&self, names: Value) -> Result<Value, &'static str> {
        self.scope(|s| dispatch_tool_describe(s, &cfg(), &json!({"names":names})))
    }
    fn assemble(&self, raw: Value, context: usize) -> AssemblyResult {
        self.scope(|s| assemble(s, &ToolSearchConfig::from_raw(&raw), context).unwrap())
    }
}
fn directory() -> Directory {
    Directory::new(collection())
}
#[test]
fn empty_passthrough() {
    let result = Directory::new(vec![]).assemble(json!({}), 5000);
    assert!(!result.stats.activated);
    assert!(result.tool_defs.is_empty())
}
#[test]
fn inactive_passthrough() {
    let result = directory().assemble(json!(false), 5000);
    assert!(!result.stats.activated);
    assert_eq!(session_tool_names(&result.tool_defs).len(), 4)
}
#[test]
fn active_manifest() {
    let result = directory().assemble(json!({}), 10000);
    assert_eq!(result.stats.deferred_count, 3);
    assert!(result.stats.deferred_tokens > 0);
    assert_eq!(result.stats.threshold_tokens, 500);
    assert_eq!(result.stats.tier, 1);
    assert_eq!(result.stats.listing_form, "full");
    assert_eq!(result.tool_defs.len(), 4);
    assert_eq!(
        session_tool_names(&result.tool_defs),
        ["web_search".into()].into()
    );
    assert!(!json!(result.tool_defs).to_string().contains("SECRET"))
}
#[test]
fn disabled_manifest() {
    let result = directory().assemble(json!({"listing":false}), 10000);
    assert_eq!(result.stats.listing_form, "none");
    assert_eq!(result.stats.tier, 2);
    assert!(!json!(result.tool_defs).to_string().contains("find_notes"))
}
#[test]
fn small_context_still_activates() {
    let r = directory().assemble(json!({}), 4);
    assert!(r.stats.activated);
    assert_eq!(r.stats.threshold_tokens, 0);
    assert_eq!(r.stats.tier, 2)
}
#[test]
fn service_limit_in_schema() {
    let r = directory().assemble(json!({"max_search_limit":2}), 8000);
    let search = &r.tool_defs[1]["function"];
    assert_eq!(search["parameters"]["properties"]["limit"]["maximum"], 2);
    assert_eq!(
        r.tool_defs[3]["function"]["parameters"]["properties"]["calls"]["maxItems"],
        1
    )
}
#[test]
fn defaults_can_be_replaced() {
    let d = Directory::new(vec![builtin("todo_list")]);
    assert!(d.assemble(Value::Null, 4000).stats.activated);
    assert!(!d.assemble(json!({"defer":[]}), 4000).stats.activated)
}
#[test]
fn explicit_defer() {
    let r = directory().assemble(json!({"defer":["web_search"]}), 5000);
    assert_eq!(r.stats.deferred_count, 4);
    assert_eq!(r.tool_defs.len(), 3)
}
#[test]
fn stable_manifest() {
    let d = directory();
    let a = d.assemble(json!({}), 10000);
    let b = d.assemble(json!({}), 10000);
    assert_eq!(a.tool_defs, b.tool_defs);
    assert_eq!(a.stats, b.stats)
}
#[test]
fn visible_sources_only() {
    let mut d = directory();
    d.denied.insert("export_sheet".into());
    let r = d.query("zzz");
    assert_eq!(r["total_available"], 2);
    assert_eq!(
        r["results"][0]["available_sources"],
        json!([{"name":"notebook","tool_count":2}])
    );
    assert!(!r.to_string().contains("tables"))
}
#[test]
fn scoped_names() {
    let mut d = directory();
    d.denied.insert("create_note".into());
    d.scope(|s| {
        assert_eq!(
            scoped_deferrable_names(s, &cfg()),
            ["find_notes".into(), "export_sheet".into()].into()
        )
    })
}
#[test]
fn hidden_describe() {
    let mut d = directory();
    d.denied.insert("find_notes".into());
    let v = d
        .describe(json!(["find_notes", "absent", "export_sheet"]))
        .unwrap();
    assert_eq!(v["not_found_count"], 2);
    assert_eq!(v["unavailable"], true);
    assert!(!v.to_string().contains("find_notes"));
    assert!(!v.to_string().contains("absent"));
    assert!(v["tools"]["export_sheet"].is_object())
}
#[test]
fn direct_describe_hint() {
    let r = directory().describe(json!("web_search")).unwrap();
    assert!(r["errors"]["web_search"].is_string());
    assert!(r["tools"]["web_search"].is_null())
}
#[test]
fn describe_unique() {
    let v = directory().describe(json!(vec!["find_notes"; 20])).unwrap();
    assert_eq!(v["tools"].as_object().unwrap().len(), 1);
    assert!(!v.to_string().contains("SECRET"));
    assert_eq!(
        v["tools"]["find_notes"]["parameters"]["required"],
        json!(["tag"])
    )
}
#[test]
fn describe_too_many() {
    let names = (0..11).map(|i| i.to_string()).collect::<Vec<_>>();
    assert!(directory().describe(json!(names)).is_err())
}
#[test]
fn invalid_queries() {
    for q in [
        json!([]),
        json!([false]),
        json!([" "]),
        json!("x".repeat(4097)),
        json!(vec!["q"; 8]),
        Value::Null,
    ] {
        assert!(directory()
            .search(json!({"queries":q}), &mut Default::default())
            .is_err())
    }
}
#[test]
fn exact_search() {
    let v = directory().query("find_notes");
    assert_eq!(v["results"][0]["outcome"], "found");
    assert_eq!(v["results"][0]["matches"][0], "find_notes");
    assert_eq!(v["tools"]["find_notes"]["required"], json!(["tag"]));
    assert!(v["tools"]["find_notes"].get("parameters").is_none());
    assert!(!v.to_string().contains("SECRET"))
}
#[test]
fn shared_records() {
    let v = directory()
        .search(
            json!({"queries":["find_notes","find_notes"],"limit":1}),
            &mut Default::default(),
        )
        .unwrap();
    assert_eq!(v["results"].as_array().unwrap().len(), 2);
    assert_eq!(v["tools"].as_object().unwrap().len(), 1)
}
#[test]
fn query_preview() {
    let v = directory().query("SECRET");
    assert!(!v.to_string().to_ascii_lowercase().contains("secret"));
    assert_eq!(v["queries"][0], "***");
    assert!(v["results"][0].get("unmatched").is_none())
}
#[test]
fn unmatched_terms() {
    let v = directory().query("the zzwombat zzapple");
    assert_eq!(v["results"][0]["unmatched"], json!(["zzapple", "zzwombat"]))
}
#[test]
fn publish_hint() {
    let v = directory().query("publish xyzzy");
    assert!(v["results"][0]["hint"]
        .as_str()
        .unwrap()
        .contains("permission"))
}
#[test]
fn exact_loaded() {
    for q in ["web_search", "Web Search", " web   search "] {
        let v = directory().query(q);
        let g = &v["results"][0];
        assert_eq!(g["outcome"], "loaded");
        assert_eq!(g["loaded"], json!(["web_search"]));
        assert_eq!(g["matches"], json!([]));
        assert_eq!(v["tools"], json!({}))
    }
}
#[test]
fn exact_beats_loaded() {
    let d = Directory::new(vec![
        plugin("alpha__fetch", "alpha", "Fetch"),
        builtin("fetch"),
    ]);
    let v = d.query("fetch");
    assert_eq!(v["results"][0]["matches"][0], "alpha__fetch")
}
#[test]
fn ambiguous_suffix() {
    let d = Directory::new(vec![
        plugin("alpha__fetch", "alpha", "Fetch"),
        plugin("beta__fetch", "beta", "Fetch"),
        builtin("fetch"),
    ]);
    let v = d.query("fetch");
    assert_eq!(v["results"][0]["outcome"], "loaded")
}
#[test]
fn loaded_without_purpose() {
    let d = Directory::new(vec![builtin("open_item")]);
    d.scope(|s| {
        let c = build_catalog(s);
        let r = resolve_with_loaded(&[], &c, "open item", 2);
        assert_eq!(r.loaded, ["open_item"]);
        assert!(resolve_with_loaded(&[], &c, "nonsense", 2)
            .loaded
            .is_empty())
    })
}
#[test]
fn groups_sorted() {
    directory().scope(|s| {
        let (_, c) = classify_tools(s, &cfg());
        assert_eq!(
            source_summary(&c),
            json!([{"name":"notebook","tool_count":2},{"name":"tables","tool_count":1}])
                .as_array()
                .unwrap()
                .clone()
        )
    })
}
fn exhaust(d: &Directory) -> SearchLedger {
    let mut ledger = SearchLedger::default();
    let v = d
        .search(json!({"queries":vec!["zzz";6]}), &mut ledger)
        .unwrap();
    assert!(v["results"][1].get("notice").is_none());
    assert!(v["results"][2]["notice"].is_string());
    assert!(ledger.refused());
    ledger
}
#[test]
fn refused_after_six() {
    let d = directory();
    let mut ledger = exhaust(&d);
    let v = d
        .search(json!({"queries":"find_notes"}), &mut ledger)
        .unwrap();
    assert_eq!(v["results"][0]["refused"], true);
    assert_eq!(v["tools"], json!({}))
}
#[test]
fn ledger_turn_change() {
    let mut d = directory();
    let mut ledger = exhaust(&d);
    d.ctx.turn_id = "next".into();
    d.search(json!({"queries":"find_notes"}), &mut ledger)
        .unwrap();
    assert!(!ledger.refused())
}
#[test]
fn ledger_requester_change() {
    let mut d = directory();
    let mut ledger = exhaust(&d);
    d.ctx.requester_id = "other".into();
    d.search(json!({"queries":"zzz"}), &mut ledger).unwrap();
    assert!(!ledger.refused())
}
#[test]
fn no_turn_no_ledger() {
    let mut d = directory();
    d.ctx.turn_id.clear();
    let mut ledger = SearchLedger::default();
    let v = d
        .search(json!({"queries":vec!["zzz";7]}), &mut ledger)
        .unwrap();
    assert!(!ledger.refused());
    assert!(!v.to_string().contains("notice"))
}
#[test]
fn new_matches_reset_misses() {
    let d = directory();
    let mut ledger = SearchLedger::default();
    d.search(
        json!({"queries":["zzz","zzz","zzz","zzz","zzz","find_notes","zzz"]}),
        &mut ledger,
    )
    .unwrap();
    assert!(!ledger.refused())
}
#[test]
fn stale_selection() {
    let mut d = directory();
    d.r.invalidate_check_fn_cache();
    assert!(d.describe(json!("find_notes")).is_err());
    assert!(d
        .search(json!({"queries":"find_notes"}), &mut Default::default())
        .is_err());
    d.scope(|s| assert!(assemble(s, &cfg(), 5000).is_err()))
}
#[test]
fn session_mismatch() {
    let mut d = directory();
    d.ctx.session_key = "other".into();
    assert!(d.describe(json!("find_notes")).is_err());
    d.scope(|s| assert!(build_catalog(s).is_empty()))
}
#[test]
fn bridge_permissions() {
    let mut d = directory();
    d.denied.insert("tool_describe".into());
    assert!(d.describe(json!("find_notes")).is_err());
    assert!(!d.assemble(Value::Null, 8000).stats.activated)
}
#[test]
fn labels_accept_serialized_envelope() {
    directory().scope(|s| {
        let v = labels_for_call(
            s,
            "tool_call",
            &json!({"calls":"[{\"name\":\"find_notes\"}]"}),
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "find_notes")
    })
}
#[test]
fn no_nested_labels() {
    directory().scope(|s| {
        assert!(labels_for_call(s, "tool_call", &json!({"name":"tool_search"})).is_empty())
    })
}
#[test]
fn config_bounds() {
    for raw in [json!(true), json!({"enabled":"auto"}), Value::Null] {
        assert_eq!(ToolSearchConfig::from_raw(&raw).enabled, "auto")
    }
    let c = ToolSearchConfig::from_raw(
        &json!({"enabled":"YES","threshold_pct":999,"max_search_limit":0,"search_default_limit":10,"listing_max_tokens":"-5"}),
    );
    assert_eq!(c.enabled, "on");
    assert_eq!(c.max_search_limit, 1);
    assert_eq!(c.search_default_limit, 1);
    assert_eq!(listing_token_budget(&c, 0), 200);
    assert_eq!(listing_token_budget(&c, 45), 45)
}
