#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_tools.rs"]
pub mod support;
use support::*;
fn names(items: &[&str]) -> Names {
    items.iter().map(|s| s.to_string()).collect()
}
use amateras_agent::tools::toolsets::{ToolSelectionKey, Toolsets};
use std::sync::Arc;
fn exercise(case: &str, platform: &str) {
    let mut r = registry();
    let mut key = ToolSelectionKey {
        enabled: Some(names(&[
            "alpha", "extras", "mcp-docs", "web", "project", "catalog",
        ])),
        disabled: Names::new(),
    };
    for (n, g) in [
        ("web_search", "web"),
        ("web_extract", "web"),
        ("read_file", "file"),
        ("terminal", "terminal"),
        ("memory", "memory"),
    ] {
        let mut tool = entry(n, g, "PRIVATE");
        tool.check_fn = Some(Arc::new(|| panic!("availability probe")));
        tool.dynamic_schema_overrides = Some(Arc::new(|| panic!("schema callback")));
        r.register(Some("route"), tool, false).unwrap()
    }
    let mut visible = r.get_all_tool_names("route");
    visible.insert("not_yours".into());
    let mut session = "route";
    match case {
        "empty" => key.enabled = Some(Names::new()),
        "implicit" => key.enabled = None,
        "all" | "star" => key.enabled = Some(names(&[if case == "all" { "all" } else { "*" }])),
        "disabled" => key.disabled = names(&["alpha", "project", "web", "catalog"]),
        "disabled_alias" => key.disabled = names(&["alias"]),
        "alias_only" => key.enabled = Some(names(&["alias"])),
        "alias_order" => {
            r.register_toolset_alias("aa", "alpha").unwrap();
            r.register_toolset_alias("zz", "alpha").unwrap()
        }
        "alias_collision" => r.register_toolset_alias("web", "mcp-docs").unwrap(),
        "server_alias" => r.register_toolset_alias("docs", "mcp-docs").unwrap(),
        "server_selected" => {
            r.register_toolset_alias("docs", "mcp-docs").unwrap();
            key.enabled = Some(names(&["docs"]))
        }
        "hidden_overlay" => {
            r.register_toolset_alias("web", "mcp-docs").unwrap();
            visible.remove("mcp__docs__find");
        }
        "subset" => visible = names(&["zulu", "web_search", "not_yours"]),
        "not_registered" => visible = names(&["read_image", "never_registered", "not_yours"]),
        "nothing" => visible.clear(),
        "other" => session = "other",
        "unknown" => session = "unknown",
        "hidden" => {
            visible.remove("first");
            visible.remove("web_search");
        }
        "cycle" => {
            r.register_toolset_alias("web", "file").unwrap();
            r.register_toolset_alias("file", "web").unwrap()
        }
        "global" => {
            r.register(None, entry("global_item", "shared", ""), false)
                .unwrap();
            visible.insert("global_item".into());
        }
        "moved" => r.move_to_scope(&Names::new(), "route").unwrap(),
        "default" | "bundles" | "platforms" | "descriptions" => (),
        _ => unreachable!(),
    }
    let before = r.generation();
    let rows = Toolsets::inventory(&r, session, platform, &visible, &key);
    assert_eq!(r.generation(), before);
    let available = r.get_all_tool_names(session);
    for row in rows.values() {
        assert!(row.tools.is_subset(&visible));
        assert!(row.tools.is_subset(&available));
        assert!(!row.tools.is_empty());
        assert!(!row.description.contains("PRIVATE"));
    }
    if session != "other" {
        assert!(!rows.values().any(|row| row.tools.contains("not_yours")))
    }
    match case {
        "empty" => assert!(rows.values().all(|row| !row.enabled)),
        "all" | "star" | "implicit" => assert!(rows.values().all(|row| row.enabled)),
        "disabled" => {
            assert!(!rows["alias"].enabled);
            assert!(!rows["web"].enabled);
            assert!(rows["extras"].enabled)
        }
        "disabled_alias" => assert!(!rows["alias"].enabled),
        "alias_only" => {
            assert!(rows["alias"].enabled);
            assert!(!rows["extras"].enabled)
        }
        "alias_order" => {
            assert_eq!(rows["aa"].canonical, "alpha");
            assert!(!rows.contains_key("alias") && !rows.contains_key("zz"))
        }
        "alias_collision" => {
            assert!(rows["web"].tools.contains("mcp__docs__find"));
            assert!(rows.contains_key("mcp-docs"))
        }
        "server_alias" | "server_selected" => {
            assert_eq!(rows["docs"].tools, names(&["mcp__docs__find"]));
            assert_eq!(rows["docs"].description, "MCP server 'docs' tools");
            assert!(rows["docs"].enabled);
            assert!(!rows.contains_key("mcp-docs"))
        }
        "hidden_overlay" => {
            assert!(!rows.contains_key("mcp-docs"));
            assert_eq!(rows["web"].tools, names(&["web_search", "web_extract"]))
        }
        "subset" => {
            assert_eq!(rows["alias"].tools, names(&["zulu"]));
            assert_eq!(rows["debugging"].tools, names(&["web_search"]));
            assert!(!rows.contains_key("extras"))
        }
        "nothing" | "unknown" | "not_registered" => assert!(rows.is_empty()),
        "other" => {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows["alias"].tools, names(&["not_yours"]))
        }
        "hidden" => {
            assert_eq!(rows["web"].tools, names(&["web_extract"]));
            assert!(!rows.contains_key("search"))
        }
        "cycle" => {
            for set in ["web", "file"] {
                assert_eq!(
                    rows[set].tools,
                    names(&["web_search", "web_extract", "read_file"])
                )
            }
        }
        "global" => assert_eq!(rows["shared"].tools, names(&["global_item"])),
        "bundles" => {
            assert_eq!(
                rows["debugging"].tools,
                names(&["web_search", "web_extract", "read_file", "terminal"])
            );
            assert_eq!(rows["search"].tools, names(&["web_search"]))
        }
        "platforms" => {
            assert_eq!(
                rows.contains_key("project"),
                matches!(platform, "desktop" | "tui")
            );
            assert_eq!(rows.contains_key("catalog"), platform == "desktop")
        }
        "descriptions" => {
            assert_eq!(rows["web"].description, "web");
            assert_eq!(rows["extras"].description, "Plugin toolset: extras")
        }
        _ => {
            assert_eq!(rows["alias"].tools, names(&["zulu", "first"]));
            assert!(rows["alias"].enabled);
            assert!(!rows["second"].enabled)
        }
    }
}
macro_rules! inventories{
    ($($case:ident),*)=>{$(mod $case{
        #[test]fn cli(){super::exercise(stringify!($case),"cli")}
        #[test]fn tui(){super::exercise(stringify!($case),"tui")}
        #[test]fn desktop(){super::exercise(stringify!($case),"desktop")}
    })*}
}
inventories!(
    default,
    empty,
    implicit,
    all,
    star,
    disabled,
    disabled_alias,
    alias_only,
    alias_order,
    alias_collision,
    server_alias,
    server_selected,
    hidden_overlay,
    subset,
    nothing,
    not_registered,
    other,
    unknown,
    hidden,
    cycle,
    global,
    moved,
    bundles,
    platforms,
    descriptions
);

#[test]
fn clear_only_orphaned_aliases() {
    let mut r = registry();
    r.register_toolset_alias("docs", "mcp-docs").unwrap();
    r.register(None, entry("shared_tool", "shared", ""), false)
        .unwrap();
    r.register(Some("route"), entry("local_tool", "shared", ""), false)
        .unwrap();
    r.register_toolset_alias("public", "shared").unwrap();
    let old = r.generation();
    r.clear_session("route");
    assert!(r.generation() > old);
    assert!(!r.aliases().contains_key("docs"));
    assert_eq!(r.aliases()["alias"], "alpha");
    assert_eq!(r.aliases()["public"], "shared");
    r.clear_session("other");
    assert!(!r.aliases().contains_key("alias"));
    assert!(r.aliases().contains_key("public"));
    r.register_toolset_alias("docs", "new_server").unwrap();
}
#[test]
fn absent_session_preserves_generation() {
    let mut r = registry();
    let old = r.generation();
    r.clear_session("unrelated");
    assert_eq!(r.generation(), old);
}
#[test]
fn moved_global_overlay_is_only_visible_under_its_route() {
    let mut r = ToolRegistry::default();
    let visible = names(&["global_tool"]);
    r.register(None, entry("global_tool", "custom", ""), false)
        .unwrap();
    r.register_toolset_alias("display", "custom").unwrap();
    r.move_to_scope(&visible, "route").unwrap();
    assert!(Toolsets::inventory(&r, "other", "cli", &visible, &Default::default()).is_empty());
    assert_eq!(
        Toolsets::inventory(&r, "route", "cli", &visible, &Default::default())["display"].tools,
        visible
    );
}
