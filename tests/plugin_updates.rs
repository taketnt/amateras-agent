#[path = "transfer/plugin_updates.rs"]
mod data;
use amateras_agent::hermes_cli::{
    plugins_cadence::{cached_git_updates, profile_check_cache},
    plugins_cmd_update::{review_update, UpdateDecision},
    plugins_cmd_update_all::{candidate_state, plan_update_all, CandidateState},
    plugins_updates::{profile_checks, public_check_results},
};
use data::state;
use serde_json::{json, Value};
#[test]
fn explicit_review() {
    let mut v = state(&["exa"]);
    let s = &mut v["staged"]["exa"];
    s["scan"] = json!("caution");
    s["manifest"]["provides_tools"] = json!(["z", "a", "a"]);
    s["manifest"]["python_dependencies"] = json!(["lib"]);
    s["manifest"]["provides_hooks"] = json!([{"name":"on_load"}]);
    v["installed"]["exa"]["manifest"]["provides_tools"] = json!(["z"]);
    for accept in [true, false] {
        let UpdateDecision::Review(reason) = review_update(&v, "exa", accept, false).unwrap()
        else {
            panic!()
        };
        assert_eq!(reason["scan_verdict"], "caution");
        assert!(reason.get("delta").is_none());
    }
    let UpdateDecision::Review(reason) = review_update(&v, "exa", false, true).unwrap() else {
        panic!()
    };
    assert_eq!(reason["consent_required"], true);
    assert_eq!(
        reason["delta"],
        json!({"tools":["a"],"hooks":["on_load"],"python_dependencies":["lib"]})
    );
    assert_eq!(
        reason["delta_lines"],
        json!(["hooks: on_load", "python_dependencies: lib", "tools: a"])
    );
    let UpdateDecision::Publish(plan) = review_update(&v, "exa", true, true).unwrap() else {
        panic!()
    };
    assert_eq!(plan["capability_changes"], reason["delta"]);
    assert_eq!(plan["grant_capabilities"], false);
    assert_eq!(plan["install_dependencies"], false);
    assert_eq!(plan["enable"], false);
    assert_eq!(plan["expected_revision"], "a".repeat(40));
}
#[test]
fn hard_blocks_never_bypassed() {
    for scan in ["dangerous", "blocked", "PRIVATE", ""] {
        let mut v = state(&["exa"]);
        v["staged"]["exa"]["scan"] = json!(scan);
        let UpdateDecision::Review(public) = review_update(&v, "exa", true, true).unwrap() else {
            panic!()
        };
        assert_eq!(public["scan_blocked"], true);
        assert!(!public.to_string().contains("PRIVATE"));
    }
}
fn reject(section: &str, key: &str, value: Value) {
    let mut v = state(&["exa"]);
    v[section]["exa"][key] = value;
    assert!(
        review_update(&v, "exa", true, true).is_err(),
        "{section}.{key}"
    );
}
macro_rules! rejected {($section:ident,$($key:ident=>$value:tt),*)=>{mod $section{
    $(#[test]fn $key(){super::reject(stringify!($section),stringify!($key),serde_json::json!($value))})*
}}}
rejected!(installed,owned=>false,dirty=>true,pinned=>true,held_with_ref=>true,running=>true,revoked=>true,
    class=>"manual",source=>"other",manifest=>{"name":"other"},update_url=>"other",revision=>"main");
rejected!(staged,verified=>false,compatible=>false,revoked=>true,local=>false,class=>"catalog",manifest=>{"name":"other"},
    digest=>"unknown",revision=>"branch",repo=>"https://x@example.org/org/exa");
#[test]
fn changed_inventory() {
    use CandidateState::*;
    let before = state(&["line", "slack"]);
    let mut now = before.clone();
    now["generation"] = json!(2);
    now["installed"]["line"]["revision"] = json!("f".repeat(40));
    assert_eq!(candidate_state(&before, &now, "slack"), Ready);
    assert_eq!(candidate_state(&before, &now, "line"), Changed);
    for key in ["pinned", "held_with_ref"] {
        let mut copy = now.clone();
        copy["installed"]["slack"][key] = json!(true);
        assert_eq!(candidate_state(&before, &copy, "slack"), Held)
    }
    for key in ["digest", "repo", "revision", "scan", "manifest"] {
        let mut copy = now.clone();
        copy["staged"]["slack"][key] = json!("other");
        assert_eq!(candidate_state(&before, &copy, "slack"), Changed)
    }
    now["installed"]["slack"]["revision"] = json!("b".repeat(40));
    assert_eq!(candidate_state(&before, &now, "slack"), Current);
    now["installed"]["slack"]["source"] = json!("elsewhere");
    assert_eq!(candidate_state(&before, &now, "slack"), Changed);
}
#[test]
fn catalog_is_bound_to_source_and_pin() {
    let mut v = state(&["slack"]);
    v["installed"]["slack"]["class"] = json!("catalog");
    let staged = &mut v["staged"]["slack"];
    staged["class"] = json!("catalog");
    staged["catalog_pin"] = json!("b".repeat(40));
    let entry = json!({"name":"slack","repo":staged["repo"],"sha":staged["revision"]});
    let checks = |catalog: &[Value], removed: &[Value]| {
        profile_checks(&v, removed, catalog).unwrap().remove(0)
    };
    assert_eq!(
        checks(std::slice::from_ref(&entry), &[])["update_available"],
        true
    );
    assert!(checks(&[], &[])["latest"].is_null());
    for field in ["sha", "name", "repo", "subdir"] {
        let mut bad = entry.clone();
        bad[field] = json!("other");
        assert!(checks(&[bad], &[])["needs_fixing"].is_string());
    }
    for removed in [
        json!({"name":"slack"}),
        json!({"repo":"https://example.org/org/slack.git"}),
    ] {
        assert!(checks(std::slice::from_ref(&entry), &[removed])["latest"].is_null());
    }
}
#[test]
fn hints_only_for_the_install_that_was_checked() {
    let mut v = state(&["exa", "slack", "line", "teams"]);
    v["staged"]["line"]["compatible"] = json!(false);
    v["installed"]["teams"]["held_with_ref"] = json!(true);
    v["staged"]["slack"]["revision"] = json!("a".repeat(40));
    let checks = profile_checks(&v, &[], &[]).unwrap();
    let plan = plan_update_all(&checks, &v["installed"]);
    assert_eq!(
        (plan.current, plan.movable.len(), plan.skipped.len()),
        (1, 1, 2)
    );
    let public = public_check_results(&checks);
    assert!(public.iter().all(|r| r.get("held").is_none()));
    let installed = v["installed"].as_object().unwrap();
    let cache = profile_check_cache(&checks, installed);
    assert_eq!(
        json!(cached_git_updates(&cache, installed)),
        json!({"exa":"b".repeat(40)})
    );
    for key in ["revision", "source", "pinned"] {
        let mut other = installed.clone();
        other.get_mut("exa").unwrap()[key] = if key == "pinned" {
            json!(true)
        } else {
            json!("x")
        };
        assert!(cached_git_updates(&cache, &other).is_empty());
    }
}
