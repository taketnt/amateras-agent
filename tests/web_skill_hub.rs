#[path = "web_skills/hub.rs"]
mod hub;
#[path = "web_skills/support.rs"]
mod support;
use amateras_agent::{
    hermes_cli::web_routers::skills::{HubAction, HubActions, HubTrust, SkillEditor, SkillHub},
    tools::{skill_revocation::Revocation, skills_guard::content_hash},
};
use hub::{catalog, skill};
use serde_json::{json, Value};
use std::{cell::RefCell, collections::BTreeMap};
use support::{get, put, request, Library};
#[derive(Default)]
struct Actions(RefCell<Vec<(String, HubAction)>>);
impl HubActions for Actions {
    fn submit(&self, p: &str, a: HubAction) -> Result<Value, u16> {
        let id = a.log_key(p);
        self.0.borrow_mut().push((p.into(), a));
        Ok(json!({"action":id}))
    }
}
fn host<'a>(l: &'a Library, actions: &'a Actions) -> SkillHub<'a> {
    SkillHub {
        editor: SkillEditor {
            library: l.host(),
            description_limit: 100,
        },
        catalogs: BTreeMap::from([("default".into(), catalog(&["official"]))]),
        actions: Some(actions),
    }
}
fn post(h: &SkillHub<'_>, path: &str, v: Value) -> Result<Value, u16> {
    request(h, "POST", path, None, v)
}
const PREVIEW: &str = "/hub/preview?identifier=official/demo";
const SCAN: &str = "/hub/scan?identifier=official/demo";
const INSTALL: &str = "/hub/install";
const UNINSTALL: &str = "/hub/uninstall";
const UPDATE: &str = "/hub/update";
fn install(h: &SkillHub<'_>) -> Result<Value, u16> {
    post(h, INSTALL, json!({"identifier":"official/demo"}))
}

mod web {
    use super::*;
    #[test]
    fn sources() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            get(&h, "/hub/sources").unwrap()["sources"][0]["id"],
            "official"
        )
    }
    #[test]
    fn official() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            get(&h, "/hub/official").unwrap()["skills"][0]["category"],
            "general"
        )
    }
    #[test]
    fn installed() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        l.root.write(
            "skills/.hub/lock.json",
            json!({"installed":{"tool":{"identifier":"official/demo","secret":"private"}}})
                .to_string(),
        );
        assert_eq!(
            get(&h, "/hub/official").unwrap()["skills"][0]["installed"],
            true
        );
        assert!(!get(&h, "/hub/sources")
            .unwrap()
            .to_string()
            .contains("private"))
    }
    #[test]
    fn damaged() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        l.root.write("skills/.hub/lock.json", "{");
        assert_eq!(get(&h, "/hub/sources").unwrap()["installed"], json!({}))
    }
    #[test]
    fn query() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            get(&h, "/hub/search?q=demo").unwrap()["results"][0]["identifier"],
            "official/demo"
        )
    }
    #[test]
    fn empty() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/search").unwrap()["results"], json!([]))
    }
    #[test]
    fn blocked_registry() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/search?q=demo&source=clawhub"), Err(400))
    }
    #[test]
    fn limit() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/search?q=demo&limit=bad"), Err(422))
    }
    #[test]
    fn empty_updates() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/updates").unwrap(), json!({"updates":[]}))
    }
    #[test]
    fn preview() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, PREVIEW).unwrap()["skill_md"], "Instructions")
    }
    #[test]
    fn trust() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, PREVIEW).unwrap()["trust_level"], "community")
    }
    #[test]
    fn files() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, PREVIEW).unwrap()["files"], json!(["SKILL.md"]))
    }
    #[test]
    fn repo() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, PREVIEW).unwrap()["repo"], "owner/tools")
    }
    #[test]
    fn tags() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, PREVIEW).unwrap()["tags"], json!(["writing"]))
    }
    #[test]
    fn unknown() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/preview?identifier=missing"), Err(404))
    }
    #[test]
    fn empty_preview() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/preview"), Err(400))
    }
    #[test]
    fn empty_scan() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/scan?identifier=%20"), Err(400))
    }
    #[test]
    fn clean() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, SCAN).unwrap()["policy"], "ask")
    }
    #[test]
    fn optional() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert!(get(&h, SCAN).unwrap()["tier1"].is_null())
    }
    #[test]
    fn no_findings() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            get(&h, SCAN).unwrap()["severity_counts"],
            json!({"critical":0,"high":0,"medium":0,"low":0})
        )
    }
    #[test]
    fn no_changes() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        get(&h, PREVIEW).unwrap();
        get(&h, SCAN).unwrap();
        assert!(actions.0.borrow().is_empty());
        assert_eq!(get(&h, "").unwrap(), json!([]))
    }
    #[test]
    fn library() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        l.add("one", "one");
        put(&h, "/toggle", json!({"name":"one","enabled":false})).unwrap();
        assert_eq!(get(&h, "").unwrap()[0]["enabled"], false)
    }
    #[test]
    fn denied_0() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/preview?identifier=clawhub/tool"), Err(409))
    }
    #[test]
    fn denied_1() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/preview?identifier=skills-sh/tool"), Err(409))
    }
    #[test]
    fn denied_2() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/preview?identifier=skills.sh/tool"), Err(409))
    }
    #[test]
    fn denied_3() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            get(&h, "/hub/preview?identifier=https://skills.sh/tool"),
            Err(409)
        )
    }
    #[test]
    fn denied_4() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            get(&h, "/hub/preview?identifier=https://clawhub.ai/tool"),
            Err(409)
        )
    }
}

mod catalogs {
    use super::*;
    #[test]
    fn builtin() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.sources[0].entries[0].trust = HubTrust::Builtin;
        assert_eq!(get(&h, SCAN).unwrap()["policy"], "allow")
    }
    #[test]
    fn metadata() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.sources[0].entries[0].files = None;
        assert_eq!(get(&h, PREVIEW).unwrap()["skill_md"], "");
        assert_eq!(get(&h, SCAN), Err(404))
    }
    #[test]
    fn category() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.sources[0].entries[0].meta.identifier = "official/dev/demo".into();
        assert_eq!(
            get(&h, "/hub/official").unwrap()["skills"][0]["category"],
            "dev"
        )
    }
    #[test]
    fn updates() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.updates = vec![
            json!({"status":"update_available","name":"new","secret":"hidden"}),
            json!({"status":"current","name":"other"}),
        ];
        assert_eq!(
            get(&h, "/hub/updates").unwrap()["updates"],
            json!([{"name":"new","source":"","identifier":""}])
        )
    }
    #[test]
    fn choose() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let mut e = skill("other", "official/demo");
        e.trust = HubTrust::Trusted;
        c.sources[0].entries.push(e);
        assert_eq!(get(&h, PREVIEW).unwrap()["source"], "other")
    }
    #[test]
    fn revoked_key() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.denied.insert("official/demo".into());
        assert_eq!(get(&h, PREVIEW), Err(409))
    }
    #[test]
    fn revoked_name() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.denied.insert("Demo".into());
        assert_eq!(get(&h, SCAN), Err(409))
    }
    #[test]
    fn revoked_repo() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.revoked
            .push(Revocation::parse(&json!({"repo":"OWNER/tools"})).unwrap());
        assert_eq!(get(&h, PREVIEW), Err(409));
        assert_eq!(install(&h), Err(409))
    }
    #[test]
    fn revoked_digest() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let hash = content_hash(c.sources[0].entries[0].files.as_ref().unwrap());
        c.revoked
            .push(Revocation::parse(&json!({"hash":hash})).unwrap());
        assert_eq!(get(&h, SCAN), Err(409));
        assert_eq!(install(&h), Err(409))
    }
    #[test]
    fn unrelated() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.revoked
            .push(Revocation::parse(&json!({"repo":"someone/other"})).unwrap());
        assert!(get(&h, PREVIEW).is_ok())
    }
    #[test]
    fn timeout() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        c.sources[0].timed_out = true;
        assert_eq!(get(&h, PREVIEW), Err(404))
    }
}

mod bundles {
    use super::*;
    #[test]
    fn sorted() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("z".into(), vec![0]);
        files.insert("A".into(), vec![0]);
        assert_eq!(
            get(&h, PREVIEW).unwrap()["files"],
            json!(["A", "SKILL.md", "z"])
        )
    }
    #[test]
    fn marker() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert(".amateras-catalog.json".into(), vec![0]);
        assert_eq!(get(&h, PREVIEW).unwrap()["files"], json!(["SKILL.md"]))
    }
    #[test]
    fn binary() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("SKILL.md".into(), vec![255]);
        assert_eq!(get(&h, PREVIEW).unwrap()["skill_md"], "(binary file)");
        assert_eq!(get(&h, SCAN), Err(400))
    }
    #[test]
    fn asset() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("assets/icon".into(), vec![255]);
        assert_eq!(get(&h, SCAN).unwrap()["findings"], json!([]))
    }
    #[test]
    fn manifest_only() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("references/help.md".into(), b"Private content".to_vec());
        assert!(!get(&h, PREVIEW)
            .unwrap()
            .to_string()
            .contains("Private content"))
    }
    #[test]
    fn empty() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.clear();
        assert_eq!(get(&h, SCAN), Err(400))
    }
    #[test]
    fn warning() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("SKILL.md".into(), "A\u{200b}B".as_bytes().to_vec());
        let v = get(&h, SCAN).unwrap();
        assert_eq!(v["policy"], "block");
        assert_eq!(v["severity_counts"]["high"], 1);
        assert_eq!(v["findings"][0]["file"], "SKILL.md")
    }
    #[test]
    fn block() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("scripts/example".into(), "A\u{200b}B".as_bytes().to_vec());
        assert_eq!(install(&h), Err(409));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn conflict() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("SKILL.md/file".into(), vec![]);
        assert_eq!(get(&h, PREVIEW), Err(400))
    }
    #[test]
    fn invalid_path_0() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("../x".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_1() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("/file".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_2() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("x//y".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_3() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("x:stream".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_4() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("__pycache__/x".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_5() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("script.pyc".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_6() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("script.pyo".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_7() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("skill.MD".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_8() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("AUX.txt".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_9() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("a/.hidden".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_10() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("trailing.".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
    #[test]
    fn invalid_path_11() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        let c = h.catalogs.get_mut("default").unwrap();
        let files = c.sources[0].entries[0].files.as_mut().unwrap();
        files.insert("a/ b".into(), vec![]);
        assert_eq!(get(&h, SCAN), Err(400));
        assert_eq!(install(&h), Err(400))
    }
}

mod actions {
    use super::*;
    #[test]
    fn install_key() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert!(install(&h).unwrap()["action"]
            .as_str()
            .unwrap()
            .starts_with("skills-install-official-demo-"))
    }
    #[test]
    fn digest() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        install(&h).unwrap();
        let expected = content_hash(
            h.catalogs["default"].sources[0].entries[0]
                .files
                .as_ref()
                .unwrap(),
        );
        assert_eq!(
            actions.0.borrow()[0].1,
            HubAction::Install {
                identifier: "official/demo".into(),
                digest: expected
            }
        );
    }
    #[test]
    fn uninstall() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        post(&h, UNINSTALL, json!({"name":"demo"})).unwrap();
        assert_eq!(
            actions.0.borrow()[0].1,
            HubAction::Uninstall {
                name: "demo".into()
            }
        );
    }
    #[test]
    fn update() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            post(&h, UPDATE, json!({})).unwrap()["action"],
            "skills-update"
        )
    }
    #[test]
    fn optional() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            post(&h, UPDATE, Value::Null).unwrap()["action"],
            "skills-update"
        )
    }
    #[test]
    fn no_handler() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        h.actions = None;
        assert_eq!(install(&h), Err(403));
        assert!(get(&h, PREVIEW).is_ok())
    }
    #[test]
    fn readonly() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        h.editor.library.writable = false;
        assert_eq!(post(&h, UPDATE, json!({})), Err(403));
        assert_eq!(install(&h), Err(403))
    }
    #[test]
    fn unknown() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, INSTALL, json!({"identifier":"missing"})), Err(404))
    }
    #[test]
    fn missing() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, INSTALL, json!({})), Err(422))
    }
    #[test]
    fn anonymous_profile() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(get(&h, "/hub/sources?profile=unknown"), Err(404))
    }
    #[test]
    fn profile() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let b = Library::new();
        let mut h = h;
        h.editor.library.profiles.insert("work".into(), b.profile());
        h.catalogs.insert("work".into(), catalog(&["github"]));
        post(
            &h,
            INSTALL,
            json!({"identifier":"github/demo","profile":"work"}),
        )
        .unwrap();
        assert_eq!(actions.0.borrow()[0].0, "work");
    }
    #[test]
    fn unconfigured() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        let mut h = h;
        h.catalogs.clear();
        assert_eq!(get(&h, PREVIEW), Err(503))
    }
    #[test]
    fn foreign() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            request(
                &h,
                "POST",
                UPDATE,
                Some("default"),
                json!({"profile":"work"})
            ),
            Err(403)
        )
    }
    #[test]
    fn foreign_query() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(
            request(
                &h,
                "GET",
                "/hub/search?profile=work",
                Some("default"),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn invalid_name_0() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":""})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn invalid_name_1() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":" "})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn invalid_name_2() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":"--yes"})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn invalid_name_3() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":"../x"})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn invalid_name_4() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":"folder/demo"})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn invalid_name_5() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":"a:b"})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn invalid_name_6() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":"a\\b"})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
    #[test]
    fn invalid_name_7() {
        let l = Library::new();
        let actions = Actions::default();
        let h = host(&l, &actions);
        assert_eq!(post(&h, UNINSTALL, json!({"name":"a\nb"})), Err(400));
        assert!(actions.0.borrow().is_empty());
    }
}
