use amateras_agent::tools::*;
use serde_json::json;
use skill_manager_batch::{plan, Tree};
use skill_provenance::Origin::*;
use skills_hub::Files;
const RAW: &str = "---\nname: demo\ndescription: Local instructions\n---\nOpen the file.\n";
fn sample() -> Files {
    [("SKILL.md".into(), RAW.as_bytes().to_vec())].into()
}
#[test]
fn edit_batch_atomicity() {
    let base = Tree::new();
    let usage = Default::default();
    let read = Default::default();
    let create = json!({"action":"create","name":"demo","content":RAW});
    let write = json!({"action":"write_file","name":"demo","file_path":"references/a.md","file_content":"help"});
    let p = plan(&base, &json!([create, write]), &usage, &read, Interactive).unwrap();
    assert_eq!(p.changes.len(), 1);
    assert!(base.is_empty());
    assert_eq!(
        skills_tool_plugin::linked_file(&p.skills["demo"], "references/a.md"),
        Some("help")
    );
    let bad = json!({"action":"patch","name":"demo","old_string":"e","new_string":"x"});
    assert!(plan(&base, &json!([create, bad]), &usage, &read, Interactive).is_err());
    assert!(plan(&base, &json!(vec![create; 21]), &usage, &read, Interactive).is_err());
    assert!(base.is_empty());
}
#[test]
fn edit_guards() {
    let base = [("demo".into(), sample())].into();
    let ops = json!([{"action":"patch","name":"demo","old_string":"Open","new_string":"Check"}]);
    let usage = Default::default();
    let read = Default::default();
    assert!(plan(&base, &ops, &usage, &read, BackgroundReview).is_err());
    let granted = ["demo".into()].into();
    let changed = plan(&base, &ops, &usage, &granted, BackgroundReview).unwrap();
    assert_eq!(changed.changes[0].actor, "curator");
    assert_ne!(
        changed.changes[0].before.as_ref(),
        Some(&changed.changes[0].after)
    );
    let locked = [(
        "demo".into(),
        skill_usage::Usage {
            locked: true,
            ..Default::default()
        },
    )]
    .into();
    assert!(plan(&base, &ops, &locked, &granted, Interactive).is_err());
}
#[test]
fn edit_quarantine() {
    for path in [
        "../file",
        "C:\\bad",
        "x/.hidden",
        "scripts/cache.PYC ",
        "scripts/__pycache__/x",
        "aux.txt",
        "SKILL.md/a",
        "skill.MD",
    ] {
        let mut f = sample();
        f.insert(path.into(), vec![]);
        assert!(skills_hub_install::quarantine_bundle(&f).is_err(), "{path}");
    }
    let mut f = sample();
    f.insert("references/a.md".into(), vec![1]);
    let mut g = sample();
    g.insert("references\\a.md".into(), vec![1]);
    assert_eq!(
        skills_hub_install::bundle_content_hash(&f).unwrap(),
        skills_hub_install::bundle_content_hash(&g).unwrap()
    );
    let hash = skills_guard::content_hash(&f);
    let r = skill_revocation::Revocation::parse(&json!({"repo":"Owner/repo","hash":hash})).unwrap();
    assert!(r.matches("owner/repo", ""));
    assert!(r.matches("", &hash));
}
#[test]
fn edit_sync_decisions() {
    use skills_sync::{decide, Decision::*};
    let old = sample();
    let mut local = old.clone();
    local.insert("scripts/a.pyc".into(), vec![]);
    assert_eq!(decide(Some(&old), Some(&local), None), KeepModified);
    assert_eq!(decide(Some(&old), None, Some(&old)), KeepRemoved);
    assert_eq!(decide(None, None, Some(&old)), Install);
    assert_eq!(decide(Some(&old), Some(&old), None), RemoveUnmodified);
    local.insert("scripts/a.py".into(), vec![]);
    assert_eq!(skills_sync_optional::tracked_files(&local).len(), 2);
    assert_eq!(skills_sync_bundled_ops::diff(&old, &local).added.len(), 2);
}
#[test]
fn catalog_rank_and_refresh() {
    let rows = json!([{"name":"other","description":"test"},{"name":"test"},{"name":"TEST"}]);
    let mut idx = skills_hub::Index {
        entries: skills_hub::parse_index("clawhub", &rows).unwrap(),
        url: "index".into(),
        etag: "tag".into(),
        confirmed: 0,
    };
    let hits = idx.search("test", Some("clawhub"), 5);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].name, "test");
    assert!(!idx.confirm_unchanged("other", "tag", 30000));
    assert!(!idx.fresh(30000));
    assert!(idx.confirm_unchanged("index", "tag", 30000));
    assert!(idx.fresh(30001));
    assert!(skills_hub::local_matches(
        &json!({"name":"one","tags":["rust"]}),
        "RUST"
    ));
}
#[test]
fn catalog_identifiers() {
    assert_eq!(
        skills_hub_github::split_repo_id("owner/repo/"),
        Some(("owner/repo", ""))
    );
    assert_eq!(
        skills_hub_skillssh::candidate_identifiers("skills.sh/a/b/c")[1],
        "a/b/skills/c"
    );
    assert!(skills_hub_github::split_repo_id("a/b/../bad").is_none());
    assert!(
        skills_hub_sources::well_known_identifier("https://127.0.0.1/.well-known/skills/demo")
            .is_none()
    );
    assert_eq!(
        skills_hub_sources::well_known_identifier(
            "https://example.org/.well-known/skills/index.json#demo"
        )
        .unwrap()
        .1,
        "demo"
    );
}
#[test]
fn catalog_advisories_and_setup() {
    let doc = json!({"required_environment_variables":["ONE","invalid-x"],"setup":{"collect_secrets":[{"env_var":"TWO"}]},"prerequisites":{"env_vars":["ONE","THREE"]}});
    assert_eq!(
        skills_tool_setup::required_environment_variables(&doc),
        ["ONE", "TWO", "THREE"]
    );
    let r = skillevaluator_scan::parse_report(
        &json!({"results":[{"validator":"scanner","status":"incomplete"}]}),
    )
    .unwrap();
    assert!(!r.passed());
    let mut views = skills_tool_dedup::Views::default();
    assert!(!views.remember("t", "n", "", "1", "hello"));
    assert!(views.remember("t", "n", "", "2", "hello"));
    assert!(!views.remember("other", "n", "", "2", "hello"));
    views.release("t", "1");
    assert!(!views.remember("t", "n", "", "3", "hello"));
}
