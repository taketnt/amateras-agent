#[path = "transfer/plugin_installation.rs"]
mod data;
use amateras_agent::hermes_cli::{
    desktop_plugin_halves::TREE_MAX_BYTES,
    desktop_plugin_install::{checked_name, desktop_install_plan, desktop_removal_plan},
    plugins_cmd_inspect::{review_source, ReviewedSource},
    plugins_cmd_install::agent_install_plan,
};
use data::*;
use serde_json::{json, Value};
fn review(v: &Value) -> ReviewedSource<'_> {
    review_source(v, &request(), &[pin()], &[], "darwin").unwrap()
}
#[test]
fn review_and_consent() {
    let v = inventory();
    let source = review(&v);
    let r = source.report();
    assert_eq!(r["agent_name"], "exa");
    assert_eq!(r["desktop_name"], "search");
    assert!(!r.to_string().contains("PRIVATE"));
    assert_eq!(r["capabilities"]["declared"], json!(["tools.override"]));
    assert!(r["capabilities"]["descriptions"]["tools.override"].is_string());
    let mut p = request();
    p["capability_consent"] = json!({"hash":r["capabilities"]["hash"],"sha":r["sha"]});
    let plan = agent_install_plan(&source, &p).unwrap();
    assert_eq!(plan["reviewed_capabilities"], json!(["tools.override"]));
    assert_eq!(plan["requested_enable"], true);
    assert_eq!(plan["pinned"], false);
    for key in ["grant_capabilities", "enable", "install_dependencies"] {
        assert_eq!(plan[key], false)
    }
    for k in ["hash", "sha", "extra"] {
        let mut bad = p.clone();
        bad["capability_consent"][k] = json!("other");
        assert_eq!(
            agent_install_plan(&source, &bad).unwrap_err(),
            "source_moved"
        )
    }
    let mut next = v.clone();
    next["staged"]["exa"]["manifest"]["capabilities"] = json!(["llm.provider_override"]);
    assert!(agent_install_plan(&review(&next), &p).is_err());
}
#[test]
fn exact_source_and_revision() {
    let mut v = inventory();
    let staged = &mut v["staged"]["exa"];
    staged["class"] = json!("git");
    staged["subdir"] = json!("addons/search");
    let repo = format!("{REPO}#addons/search");
    let mut p = json!({"repo":repo});
    let source = review_source(&v, &p, &[], &[], "linux").unwrap();
    assert!(agent_install_plan(&source, &p).is_err());
    p["ref"] = json!("A".repeat(40));
    assert_eq!(agent_install_plan(&source, &p).unwrap()["pinned"], true);
    for id in [
        REPO,
        "../exa",
        "https://user@example.org/org/search.git",
        "https://example.org/org/search.git#../search",
        "file:///private",
    ] {
        assert!(review_source(&v, &json!({"identifier":id}), &[], &[], "linux").is_err())
    }
    assert!(review_source(&v, &p, &[], &[json!({"repo":REPO})], "linux").is_err());
    v["staged"]["line"] = v["staged"]["exa"].clone();
    assert!(review_source(&v, &p, &[], &[], "linux").is_err())
}
#[test]
fn catalog_replaces_client_url() {
    let v = inventory();
    let p = json!({"identifier":"https://wrong.example.org/other","catalog_name":"exa"});
    let parsed = review_source(&v, &p, &[pin()], &[], "darwin").unwrap();
    assert_eq!(agent_install_plan(&parsed, &p).unwrap()["source"], REPO);
    assert!(review_source(&v, &p, &[pin()], &[], "linux").is_err());
    assert!(review_source(&v, &p, &[pin(), pin()], &[], "darwin").is_err());
    for removed in [
        json!({"name":"exa"}),
        json!({"repo":"https://EXAMPLE.org/org/search"}),
    ] {
        assert!(review_source(&v, &p, &[pin()], &[removed], "darwin").is_err())
    }
}
#[test]
fn desktop_names() {
    for name in [
        "",
        "../tree",
        ".stage",
        "dir.",
        "foo/bar",
        "a\\b",
        "a:b",
        "a\0b",
        "COM0.txt",
        "con",
        "cOnIn$",
        "clock$",
        "LPT²",
        "AUX .txt",
        "NUL",
        "prn",
        &"n".repeat(129),
    ] {
        assert!(checked_name(name).is_err(), "{name:?}")
    }
    for name in ["検索", "exa", "concrete", "AUX2", "drive.plugin"] {
        assert_eq!(checked_name(name).unwrap(), name)
    }
}
#[test]
fn desktop_layout_and_pairing() {
    let mut v = inventory();
    let plan = desktop_install_plan(&review(&v), &request()).unwrap();
    assert_eq!(plan["layout"], "desktop");
    assert_eq!(plan["path"], "/profile/desktop-plugins/exa");
    assert_eq!(plan["package"], "exa");
    assert!(plan["catalog_name"].is_null());
    v["staged"]["exa"]["files"] = json!(["plugin.js", "desktop/plugin.js"]);
    let plan = desktop_install_plan(&review(&v), &request()).unwrap();
    assert_eq!(plan["layout"], "");
    assert_eq!(plan["skip"], json!([".git", "__pycache__"]));
    assert_eq!(plan["catalog_name"], "exa");
    assert_eq!(plan["name"], "search");
    assert!(plan["package"].is_null());
    v["desktop_installed"]["search"] = old();
    assert_eq!(
        desktop_install_plan(&review(&v), &request()).unwrap()["adopt_only"],
        true
    );
    v["desktop_installed"]["search"]["desktop_digest"] = json!("e".repeat(64));
    assert_eq!(
        desktop_install_plan(&review(&v), &request()).unwrap_err(),
        "exists"
    );
    let mut p = request();
    p["force"] = json!(true);
    assert_eq!(
        desktop_install_plan(&review(&v), &p).unwrap()["adopt_only"],
        false
    )
}
#[test]
fn owned_desktop_only() {
    let mut v = inventory();
    assert!(desktop_removal_plan(&v, "exa", true).is_err());
    v["desktop_installed"]["exa"] = old();
    v["desktop_installed"]["exa"]["package"] = json!("exa");
    assert!(desktop_removal_plan(&v, "exa", false).is_err());
    let plan = desktop_removal_plan(&v, "exa", true).unwrap();
    assert_eq!(plan["unpaired_from"], "exa");
    assert_eq!(plan["expected_digest"], "d".repeat(64));
    for field in ["regular", "owned", "digest"] {
        let mut bad = v.clone();
        bad["desktop_installed"]["exa"][field] = json!(false);
        assert!(desktop_removal_plan(&bad, "exa", true).is_err());
    }
    for root in ["/", "relative", "/profile/../outside"] {
        v["desktop_root"] = json!(root);
        assert!(desktop_removal_plan(&v, "exa", true).is_err())
    }
}
#[test]
fn protected_replacement() {
    let mut v = inventory();
    v["installed"]["exa"] = json!({"class":"catalog","source":REPO,"owned":true,"dirty":false,
        "running":false,"pinned":false,"revoked":false,"manifest":{"name":"exa"},"revision":"d".repeat(40)});
    let mut p = request();
    assert_eq!(agent_install_plan(&review(&v), &p).unwrap_err(), "exists");
    p["force"] = json!(true);
    assert_eq!(
        agent_install_plan(&review(&v), &p).unwrap()["expected_revision"],
        "d".repeat(40)
    );
    for k in [
        "pinned",
        "held_with_ref",
        "revoked",
        "dirty",
        "running",
        "owned",
    ] {
        let mut other = v.clone();
        other["installed"]["exa"][k] = json!(k != "owned");
        assert!(agent_install_plan(&review(&other), &p).is_err(), "{k}")
    }
}
#[test]
fn desktop_tree_limits() {
    for (key, value) in [
        ("desktop_bytes", json!(TREE_MAX_BYTES + 1)),
        ("desktop_regular", json!(false)),
        ("desktop_digest", json!("not verified")),
        ("scan", json!("dangerous")),
        ("compatible", json!(false)),
    ] {
        let mut v = inventory();
        v["staged"]["exa"][key] = value;
        assert!(
            desktop_install_plan(&review(&v), &request()).is_err(),
            "{key}"
        );
    }
    let mut v = inventory();
    v["staged"]["exa"]["files"] = json!(["plugin.js", ".hermes-package.json"]);
    assert!(desktop_install_plan(&review(&v), &request()).is_err());
}
macro_rules! reject {($($key:ident=>$value:tt),*)=>{$(
    #[test]fn $key(){
        let mut v=inventory();
        v["staged"]["exa"][stringify!($key)]=json!($value);
        assert!(review_source(&v,&request(),&[pin()],&[],"darwin").is_err());
    }
)*}}
reject!(verified=>false,revoked=>true,local=>false,manifest=>{"name":"other"},digest=>"broken",
    files=>["../entry"],catalog_pin=>"other",revision=>"main",class=>"git",subdir=>"other",repo=>"https://example.org/org/other");
