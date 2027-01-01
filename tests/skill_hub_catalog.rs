#[path = "web_skills/hub.rs"]
mod hub;
use amateras_agent::hermes_cli::{
    web_routers::skills::{HubCatalog, HubTrust},
    web_server_profiles::{hub_action_name, installed_hub_identifiers},
};
use hub::{catalog, skill, source};
use serde_json::{json, Value};
fn search(c: &HubCatalog, q: &str, source: &str) -> Value {
    c.search(q, source, 20, &json!({})).unwrap()
}
fn results(c: &HubCatalog) -> Value {
    search(c, "demo", "all")["results"].take()
}
fn installed(v: Value) -> Value {
    installed_hub_identifiers(&json!({"installed":v}))
}

mod badges {
    use super::*;
    #[test]
    fn none() {
        assert_eq!(installed(Value::Null), json!({}))
    }
    #[test]
    fn malformed() {
        assert_eq!(installed(json!([1])), json!({}))
    }
    #[test]
    fn empty() {
        assert_eq!(installed(json!({"a":{"identifier":""}})), json!({}))
    }
    #[test]
    fn missing() {
        assert_eq!(installed(json!({"a":{"name":"x"}})), json!({}))
    }
    #[test]
    fn name() {
        assert_eq!(
            installed(json!({"a":{"identifier":"id"}}))["id"]["name"],
            "a"
        )
    }
    #[test]
    fn declared() {
        assert_eq!(
            installed(json!({"a":{"name":"n","identifier":"id"}}))["id"]["name"],
            "n"
        )
    }
    #[test]
    fn fields() {
        assert_eq!(
            installed(
                json!({"a":{"identifier":"id","trust_level":"builtin","scan_verdict":"safe","install_path":"private"}})
            )["id"],
            json!({"name":"a","trust_level":"builtin","scan_verdict":"safe"})
        )
    }
    #[test]
    fn alias() {
        assert_eq!(
            installed(json!({"a":{"identifier":"@user/tool","source":"clawhub"}}))["clawhub/tool"]
                ["name"],
            "a"
        )
    }
    #[test]
    fn bare() {
        assert_eq!(
            installed(json!({"a":{"identifier":"tool","source":"clawhub"}}))["clawhub/tool"]
                ["name"],
            "a"
        )
    }
    #[test]
    fn keep_original() {
        assert_eq!(
            installed(json!({"a":{"identifier":"@user/tool","source":"clawhub"}}))["@user/tool"]
                ["name"],
            "a"
        )
    }
    #[test]
    fn exact() {
        assert_eq!(
            installed(
                json!({"a":{"identifier":"@user/tool","source":"clawhub"},"b":{"identifier":"clawhub/tool"}})
            )["clawhub/tool"]["name"],
            "b"
        )
    }
    #[test]
    fn foreign() {
        assert!(
            installed(json!({"a":{"identifier":"@user/tool","source":"official"}}))
                .get("clawhub/tool")
                .is_none()
        )
    }
    #[test]
    fn nested() {
        assert_eq!(
            installed(json!({"a":{"identifier":"owner/repo/path","source":"clawhub"}}))
                .as_object()
                .unwrap()
                .len(),
            1
        )
    }
}

mod actions {
    use super::*;
    #[test]
    fn independent() {
        assert_ne!(
            hub_action_name("install", "x", "a"),
            hub_action_name("install", "x", "b")
        )
    }
    #[test]
    fn stable() {
        assert_eq!(
            hub_action_name("install", "x", " A "),
            hub_action_name("install", "x", "a")
        )
    }
    #[test]
    fn distinct() {
        assert_ne!(
            hub_action_name("install", "x-y", "a"),
            hub_action_name("install", "x/y", "a")
        )
    }
    #[test]
    fn verb() {
        assert_ne!(
            hub_action_name("install", "x", "a"),
            hub_action_name("uninstall", "x", "a")
        )
    }
    #[test]
    fn invalid() {
        assert!(hub_action_name("other", "x", "a").is_none())
    }
    #[test]
    fn slug() {
        assert!(hub_action_name("install", "Acme//One_Two", "a")
            .unwrap()
            .starts_with("skills-install-acme-one-two-"))
    }
    #[test]
    fn fallback() {
        assert!(hub_action_name("install", "日本語", "a")
            .unwrap()
            .starts_with("skills-install-skill-"))
    }
    #[test]
    fn bound() {
        assert_eq!(
            hub_action_name("install", &"x".repeat(100), "a")
                .unwrap()
                .len(),
            "skills-install-".len() + 48 + 9
        )
    }
}

mod sources {
    use super::*;
    #[test]
    fn official() {
        assert_eq!(
            catalog(&["official"]).sources(&json!({}))["sources"][0]["label"],
            "Official catalog"
        )
    }
    #[test]
    fn hermes_index() {
        assert_eq!(
            catalog(&["hermes-index"]).sources(&json!({}))["sources"][0]["label"],
            "Hermes Index"
        )
    }
    #[test]
    fn well_known() {
        assert_eq!(
            catalog(&["well-known"]).sources(&json!({}))["sources"][0]["label"],
            "Well-Known"
        )
    }
    #[test]
    fn url() {
        assert_eq!(
            catalog(&["url"]).sources(&json!({}))["sources"][0]["label"],
            "Direct URL"
        )
    }
    #[test]
    fn github() {
        assert_eq!(
            catalog(&["github"]).sources(&json!({}))["sources"][0]["label"],
            "GitHub"
        )
    }
    #[test]
    fn lobehub() {
        assert_eq!(
            catalog(&["lobehub"]).sources(&json!({}))["sources"][0]["label"],
            "LobeHub"
        )
    }
    #[test]
    fn browse_sh() {
        assert_eq!(
            catalog(&["browse-sh"]).sources(&json!({}))["sources"][0]["label"],
            "browse.sh"
        )
    }
    #[test]
    fn custom() {
        assert_eq!(
            catalog(&["custom"]).sources(&json!({}))["sources"][0]["label"],
            "custom"
        )
    }
    #[test]
    fn dup() {
        assert_eq!(
            catalog(&["a", "a"]).sources(&json!({}))["sources"]
                .as_array()
                .unwrap()
                .len(),
            1
        )
    }
    #[test]
    fn reserved() {
        assert_eq!(
            catalog(&["clawhub", "skills.sh", "skills-sh", " "]).sources(&json!({}))["sources"],
            json!([])
        )
    }
    #[test]
    fn available() {
        assert_eq!(
            catalog(&["hermes-index"]).sources(&json!({}))["index_available"],
            true
        )
    }
    #[test]
    fn offline() {
        let mut c = catalog(&["hermes-index"]);
        c.sources[0].available = false;
        assert_eq!(c.sources(&json!({}))["featured"], json!([]))
    }
    #[test]
    fn featured() {
        let mut c = catalog(&["hermes-index"]);
        c.sources[0].entries = vec![skill("github", "a"); 19];
        assert_eq!(
            c.sources(&json!({}))["featured"].as_array().unwrap().len(),
            12
        )
    }
    #[test]
    fn timeout() {
        let mut c = catalog(&["hermes-index"]);
        c.sources[0].timed_out = true;
        assert_eq!(c.sources(&json!({}))["featured"], json!([]))
    }
    #[test]
    fn rate_limited() {
        let mut c = catalog(&["github"]);
        c.sources[0].rate_limited = true;
        assert_eq!(c.sources(&json!({}))["sources"][0]["rate_limited"], true)
    }
    #[test]
    fn installed() {
        assert_eq!(catalog(&[]).sources(&json!({"a":1}))["installed"]["a"], 1)
    }
    #[test]
    fn searchable_github() {
        assert_eq!(
            catalog(&["github", "hermes-index"]).sources(&json!({}))["sources"][0]["searchable"],
            false
        )
    }
    #[test]
    fn searchable_lobehub() {
        assert_eq!(
            catalog(&["lobehub", "hermes-index"]).sources(&json!({}))["sources"][0]["searchable"],
            false
        )
    }
    #[test]
    fn searchable_well_known() {
        assert_eq!(
            catalog(&["well-known", "hermes-index"]).sources(&json!({}))["sources"][0]
                ["searchable"],
            false
        )
    }
    #[test]
    fn searchable_official() {
        assert_eq!(
            catalog(&["official", "hermes-index"]).sources(&json!({}))["sources"][0]["searchable"],
            true
        )
    }
    #[test]
    fn searchable_browse_sh() {
        assert_eq!(
            catalog(&["browse-sh", "hermes-index"]).sources(&json!({}))["sources"][0]["searchable"],
            true
        )
    }
}

mod searching {
    use super::*;
    #[test]
    fn name() {
        assert_eq!(
            search(&catalog(&["github"]), "demo", "all")["results"][0]["name"],
            "Demo"
        )
    }
    #[test]
    fn mixed() {
        assert_eq!(
            search(&catalog(&["github"]), "DEmo", "all")["results"][0]["name"],
            "Demo"
        )
    }
    #[test]
    fn space() {
        assert_eq!(
            search(&catalog(&["github"]), "  demo ", "all")["results"][0]["name"],
            "Demo"
        )
    }
    #[test]
    fn tag() {
        assert_eq!(
            search(&catalog(&["github"]), "WRITING", "all")["results"][0]["name"],
            "Demo"
        )
    }
    #[test]
    fn desc() {
        assert_eq!(
            search(&catalog(&["github"]), "sample", "all")["results"][0]["name"],
            "Demo"
        )
    }
    #[test]
    fn id() {
        assert_eq!(
            search(&catalog(&["github"]), "github/", "all")["results"][0]["name"],
            "Demo"
        )
    }
    #[test]
    fn empty() {
        assert_eq!(
            catalog(&["github"])
                .search(" ", "all", 10, &json!({"x":1}))
                .unwrap(),
            json!({"results":[],"installed":{},"source_counts":{},"timed_out":[]})
        )
    }
    #[test]
    fn unknown() {
        assert_eq!(
            search(&catalog(&["official"]), "demo", "missing")["results"],
            json!([])
        )
    }
    #[test]
    fn scope() {
        assert_eq!(
            search(&catalog(&["official", "github"]), "demo", "github")["source_counts"],
            json!({"github":1})
        )
    }
    #[test]
    fn miss() {
        assert_eq!(
            search(&catalog(&["github"]), "absent", "all")["source_counts"]["github"],
            0
        )
    }
    #[test]
    fn late() {
        let mut c = catalog(&["github"]);
        c.sources[0].timed_out = true;
        assert_eq!(search(&c, "demo", "all")["timed_out"], json!(["github"]));
        assert_eq!(results(&c), json!([]))
    }
    #[test]
    fn index() {
        assert_eq!(
            results(&catalog(&["hermes-index", "github"]))[0]["source"],
            "hermes-index"
        )
    }
    #[test]
    fn index_filter() {
        let mut c = catalog(&["hermes-index"]);
        c.sources[0].entries.push(skill("github", "owner/demo"));
        assert_eq!(
            search(&c, "demo", "github")["results"][0]["identifier"],
            "owner/demo"
        )
    }
    #[test]
    fn fallback() {
        let mut c = catalog(&["hermes-index", "github", "well-known", "lobehub"]);
        c.sources[0].entries.clear();
        assert_eq!(
            search(&c, "demo", "all")["source_counts"],
            json!({"hermes-index":0,"well-known":1,"lobehub":1})
        )
    }
    #[test]
    fn offline() {
        let mut c = catalog(&["hermes-index", "github"]);
        c.sources[0].available = false;
        assert_eq!(results(&c)[0]["source"], "github")
    }
    #[test]
    fn priority() {
        let mut c = catalog(&["a", "b"]);
        c.sources[1].entries[0].meta.identifier = "a/demo".into();
        c.sources[1].entries[0].trust = HubTrust::Trusted;
        assert_eq!(results(&c)[0]["source"], "b");
        assert_eq!(results(&c).as_array().unwrap().len(), 1)
    }
    #[test]
    fn builtin() {
        let mut c = catalog(&["a", "b"]);
        c.sources[0].entries[0].trust = HubTrust::Builtin;
        c.sources[1].entries[0].meta.identifier = "a/demo".into();
        assert_eq!(results(&c)[0]["source"], "a")
    }
    #[test]
    fn stable() {
        let mut c = catalog(&["a", "b"]);
        c.sources[1].entries[0].meta.identifier = "a/demo".into();
        assert_eq!(results(&c)[0]["source"], "a")
    }
    #[test]
    fn order() {
        let mut c = catalog(&["a", "b"]);
        let mut hit = skill("c", "a/demo");
        hit.trust = HubTrust::Builtin;
        c.sources.push(source("c"));
        c.sources[2].entries.push(hit);
        assert_eq!(results(&c)[0]["source"], "c");
        assert_eq!(results(&c)[1]["source"], "b")
    }
    #[test]
    fn filtered() {
        let mut c = catalog(&["hermes-index"]);
        c.sources[0].entries = vec![skill("clawhub", "demo"), skill("github", "skills.sh/demo")];
        assert_eq!(results(&c), json!([]))
    }
    #[test]
    fn excluded_0() {
        assert_eq!(
            catalog(&[]).search("demo", "clawhub", 20, &Value::Null),
            Err(400)
        )
    }
    #[test]
    fn excluded_1() {
        assert_eq!(
            catalog(&[]).search("demo", "skills.sh", 20, &Value::Null),
            Err(400)
        )
    }
    #[test]
    fn excluded_2() {
        assert_eq!(
            catalog(&[]).search("demo", "skills-sh", 20, &Value::Null),
            Err(400)
        )
    }
    #[test]
    fn excluded_3() {
        assert_eq!(
            catalog(&[]).search("demo", " CLAWHUB ", 20, &Value::Null),
            Err(400)
        )
    }
    #[test]
    fn limit_0() {
        let mut c = catalog(&["custom"]);
        c.sources[0].entries = (0..60)
            .map(|n| skill("custom", &format!("demo-{n}")))
            .collect();
        let out = c.search("demo", "all", -1, &json!({})).unwrap();
        assert_eq!(out["results"].as_array().unwrap().len(), 1);
        assert_eq!(out["source_counts"]["custom"], 60)
    }
    #[test]
    fn limit_1() {
        let mut c = catalog(&["custom"]);
        c.sources[0].entries = (0..60)
            .map(|n| skill("custom", &format!("demo-{n}")))
            .collect();
        let out = c.search("demo", "all", 0, &json!({})).unwrap();
        assert_eq!(out["results"].as_array().unwrap().len(), 1);
        assert_eq!(out["source_counts"]["custom"], 60)
    }
    #[test]
    fn limit_2() {
        let mut c = catalog(&["custom"]);
        c.sources[0].entries = (0..60)
            .map(|n| skill("custom", &format!("demo-{n}")))
            .collect();
        let out = c.search("demo", "all", 2, &json!({})).unwrap();
        assert_eq!(out["results"].as_array().unwrap().len(), 2);
        assert_eq!(out["source_counts"]["custom"], 60)
    }
    #[test]
    fn limit_3() {
        let mut c = catalog(&["custom"]);
        c.sources[0].entries = (0..60)
            .map(|n| skill("custom", &format!("demo-{n}")))
            .collect();
        let out = c.search("demo", "all", 50, &json!({})).unwrap();
        assert_eq!(out["results"].as_array().unwrap().len(), 50);
        assert_eq!(out["source_counts"]["custom"], 60)
    }
    #[test]
    fn limit_4() {
        let mut c = catalog(&["custom"]);
        c.sources[0].entries = (0..60)
            .map(|n| skill("custom", &format!("demo-{n}")))
            .collect();
        let out = c.search("demo", "all", 100, &json!({})).unwrap();
        assert_eq!(out["results"].as_array().unwrap().len(), 50);
        assert_eq!(out["source_counts"]["custom"], 60)
    }
}
