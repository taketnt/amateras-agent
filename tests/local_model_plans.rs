use amateras_agent::hermes_cli::{
    local_runtime::{
        catalog::{packaged_catalog, CatalogEntry},
        estimator::HardwareBudget,
    },
    web_routers::local_models::*,
};
use serde_json::{json, Value};
const REPO: &str = "team/demo";
fn paths(rows: Value) -> Result<(String, Vec<DownloadFile>), u16> {
    browsed_files(REPO, rows.as_array().unwrap())
}
fn model() -> CatalogEntry {
    packaged_catalog().unwrap().remove(0)
}
fn budget() -> HardwareBudget {
    HardwareBudget {
        usable_vram_bytes: 128 << 30,
        total_device_bytes: 128 << 30,
        ..Default::default()
    }
}
fn view<'a>(
    entries: &'a [CatalogEntry],
    budget: &'a HardwareBudget,
    inventory: &'a Inventory,
) -> CatalogView<'a> {
    CatalogView {
        entries,
        budget,
        inventory,
        backend: "auto",
        tag: "b999999",
    }
}

mod repos {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(browsed_files("", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn single() {
        assert_eq!(browsed_files("repo", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn empty_owner() {
        assert_eq!(browsed_files("/repo", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn empty_repo() {
        assert_eq!(browsed_files("team/", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn double() {
        assert_eq!(browsed_files("team//repo", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn third() {
        assert_eq!(browsed_files("a/b/c", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn colon() {
        assert_eq!(browsed_files("team/a:1", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn parent() {
        assert_eq!(browsed_files("../demo", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn current() {
        assert_eq!(browsed_files("./demo", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn space() {
        assert_eq!(browsed_files("team /demo", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn query() {
        assert_eq!(
            browsed_files("team/demo?a", &[json!("demo.gguf")]),
            Err(422)
        )
    }
    #[test]
    fn fragment() {
        assert_eq!(
            browsed_files("team/demo#x", &[json!("demo.gguf")]),
            Err(422)
        )
    }
    #[test]
    fn escape() {
        assert_eq!(browsed_files("team/%2E", &[json!("demo.gguf")]), Err(422))
    }
    #[test]
    fn backslash() {
        assert_eq!(
            browsed_files("team\\a/demo", &[json!("demo.gguf")]),
            Err(422)
        )
    }
    #[test]
    fn blocked() {
        assert_eq!(
            browsed_files("NousResearch/demo", &[json!("demo.gguf")]),
            Err(422)
        )
    }
    #[test]
    fn mixed() {
        assert_eq!(
            browsed_files("nousresearch/demo", &[json!("demo.gguf")]),
            Err(422)
        )
    }
    #[test]
    fn scheme() {
        assert_eq!(
            browsed_files("https://example.org/team/repo", &[json!("demo.gguf")]),
            Err(422)
        )
    }
}

mod paths_rejected {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(paths(json!([])), Err(422))
    }
    #[test]
    fn missing() {
        assert_eq!(paths(json!(["readme.txt"])), Err(422))
    }
    #[test]
    fn number() {
        assert_eq!(paths(json!([1])), Err(422))
    }
    #[test]
    fn missing_id() {
        assert_eq!(paths(json!([".gguf"])), Err(422))
    }
    #[test]
    fn absolute() {
        assert_eq!(paths(json!(["/tmp/a.gguf"])), Err(422))
    }
    #[test]
    fn parent() {
        assert_eq!(paths(json!(["../a.gguf"])), Err(422))
    }
    #[test]
    fn inner() {
        assert_eq!(paths(json!(["a/../b.gguf"])), Err(422))
    }
    #[test]
    fn here() {
        assert_eq!(paths(json!(["./a.gguf"])), Err(422))
    }
    #[test]
    fn double() {
        assert_eq!(paths(json!(["a//a.gguf"])), Err(422))
    }
    #[test]
    fn drive() {
        assert_eq!(paths(json!(["C:/demo.gguf"])), Err(422))
    }
    #[test]
    fn query() {
        assert_eq!(paths(json!(["model?data.gguf"])), Err(422))
    }
    #[test]
    fn fragment() {
        assert_eq!(paths(json!(["model#data.gguf"])), Err(422))
    }
    #[test]
    fn encoded() {
        assert_eq!(paths(json!(["%2E%2E/a.gguf"])), Err(422))
    }
    #[test]
    fn control() {
        assert_eq!(paths(json!(["a\nb.gguf"])), Err(422))
    }
    #[test]
    fn leading() {
        assert_eq!(paths(json!([" a.gguf"])), Err(422))
    }
    #[test]
    fn glob() {
        assert_eq!(paths(json!(["*.gguf"])), Err(422))
    }
    #[test]
    fn multiple() {
        assert_eq!(paths(json!(["one.gguf", "two.gguf"])), Err(422))
    }
    #[test]
    fn missing_part() {
        assert_eq!(paths(json!(["a-00001-of-00002.gguf"])), Err(422))
    }
    #[test]
    fn only_tail() {
        assert_eq!(paths(json!(["a-00002-of-00002.gguf"])), Err(422))
    }
    #[test]
    fn reversed() {
        assert_eq!(
            paths(json!(["a-00002-of-00002.gguf", "a-00001-of-00002.gguf"])),
            Err(422)
        )
    }
    #[test]
    fn duplicate() {
        assert_eq!(
            paths(json!(["a-00001-of-00002.gguf", "a-00001-of-00002.gguf"])),
            Err(422)
        )
    }
    #[test]
    fn different() {
        assert_eq!(
            paths(json!(["a-00001-of-00002.gguf", "b-00002-of-00002.gguf"])),
            Err(422)
        )
    }
    #[test]
    fn folder() {
        assert_eq!(
            paths(json!([
                "a/a-00001-of-00002.gguf",
                "b/a-00002-of-00002.gguf"
            ])),
            Err(422)
        )
    }
    #[test]
    fn zero() {
        assert_eq!(paths(json!(["a-00000-of-00002.gguf"])), Err(422))
    }
    #[test]
    fn past() {
        assert_eq!(paths(json!(["a-00003-of-00002.gguf"])), Err(422))
    }
    #[test]
    fn zero_total() {
        assert_eq!(paths(json!(["a-00001-of-00000.gguf"])), Err(422))
    }
}

mod selection {
    use super::*;
    #[test]
    fn plain() {
        let (id, files) = paths(json!(["sub/demo.gguf"])).unwrap();
        assert_eq!(id, "demo");
        assert_eq!(files[0].path, "sub/demo.gguf");
        assert_eq!(files[0].local_name, "demo.gguf")
    }
    #[test]
    fn case() {
        assert_eq!(paths(json!(["MODEL.GGUF"])).unwrap().0, "MODEL")
    }
    #[test]
    fn unicode() {
        assert_eq!(paths(json!(["日本語.gguf"])).unwrap().0, "日本語")
    }
    #[test]
    fn skip() {
        assert_eq!(
            paths(json!(["readme.md", "model.gguf"])).unwrap().1.len(),
            1
        )
    }
    #[test]
    fn space() {
        assert_eq!(paths(json!(["my model.gguf"])).unwrap().0, "my model")
    }
    #[test]
    fn split() {
        let (id, f) = paths(json!([
            "folder/a-00001-of-00002.gguf",
            "folder/a-00002-of-00002.gguf"
        ]))
        .unwrap();
        assert_eq!(id, "a");
        assert_eq!(f.len(), 2);
        assert_eq!(f[1].local_name, "a-00002-of-00002.gguf")
    }
    #[test]
    fn details() {
        let (_, v) = paths(json!(["a.gguf"])).unwrap();
        let f = &v[0];
        assert_eq!(f.repo, REPO);
        assert_eq!(f.revision, "main");
        assert_eq!(f.size_bytes, 0);
        assert!(!f.asset && !f.optional)
    }
    #[test]
    fn all_catalog() {
        for entry in packaged_catalog().unwrap() {
            for v in &entry.variants {
                let plan = catalog_files(&entry, v).unwrap();
                assert_eq!(plan.len(), entry.download_files(v).len());
                assert_eq!(
                    plan.iter().map(|f| f.size_bytes).sum::<u64>(),
                    entry.download_bytes(v)
                )
            }
        }
    }
}

fn demo() -> CatalogEntry {
    let mut e = model();
    e.id = "family".into();
    e.repo = REPO.into();
    e.min_engine.clear();
    e.variants.truncate(1);
    e.variants[0].files.truncate(1);
    let f = &mut e.variants[0].files[0];
    f.local = None;
    f.repo = None;
    f.path = "model.gguf".into();
    f.size_bytes = 4096;
    f.revision = "main".into();
    let mut asset = f.clone();
    asset.path = "companion.gguf".into();
    e.mmproj = Some(asset);
    e.draft = None;
    e.mtp_head = None;
    e
}
fn disk() -> Inventory {
    Inventory {
        files: [
            "model.gguf",
            "other.gguf",
            "model.gguf.bak",
            "../model.gguf",
        ]
        .map(String::from)
        .into(),
        assets: ["companion.gguf".into()].into(),
        staged: ["model".into(), "other".into()].into(),
    }
}

mod manifest {
    use super::*;
    #[test]
    fn no_files() {
        let mut e = demo();
        e.variants[0].files.clear();
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(409))
    }
    #[test]
    fn bad_repo() {
        let mut e = demo();
        e.repo = "a".into();
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(422))
    }
    #[test]
    fn bad_remote() {
        let mut e = demo();
        e.variants[0].files[0].path = "../x".into();
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(422))
    }
    #[test]
    fn bad_local() {
        let mut e = demo();
        e.variants[0].files[0].local = Some("/a".into());
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(422))
    }
    #[test]
    fn bad_ref() {
        let mut e = demo();
        e.variants[0].files[0].revision = "bad ref".into();
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(422))
    }
    #[test]
    fn bad_asset() {
        let mut e = demo();
        e.mmproj.as_mut().unwrap().repo = Some("a".into());
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(422))
    }
    #[test]
    fn duplicate_asset() {
        let mut e = demo();
        e.draft = e.mmproj.clone();
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(409))
    }
    #[test]
    fn case_collision() {
        let mut e = demo();
        let mut f = e.variants[0].files[0].clone();
        f.path = "MODEL.gguf".into();
        e.variants[0].files.push(f);
        assert_eq!(catalog_files(&e, &e.variants[0]), Err(409))
    }
    #[test]
    fn alternate() {
        let mut e = demo();
        e.mmproj.as_mut().unwrap().repo = Some("another/files".into());
        let files = catalog_files(&e, &e.variants[0]).unwrap();
        assert_eq!(files[1].repo, "another/files");
        assert_eq!(files[0].repo, REPO)
    }
    #[test]
    fn draft() {
        let mut e = demo();
        e.draft = e.mmproj.take();
        let f = catalog_files(&e, &e.variants[0]).unwrap();
        assert!(f[1].asset && f[1].optional)
    }
    #[test]
    fn mtp() {
        let mut e = demo();
        e.mtp_head = e.mmproj.take();
        let f = catalog_files(&e, &e.variants[0]).unwrap();
        assert!(f[1].asset && !f[1].optional)
    }
    #[test]
    fn rename() {
        let mut e = demo();
        e.mmproj.as_mut().unwrap().local = Some("local.gguf".into());
        let f = catalog_files(&e, &e.variants[0]).unwrap();
        assert_eq!(f[1].local_name, "local.gguf");
        assert_eq!(f[1].path, "companion.gguf")
    }
    #[test]
    fn separate_dirs() {
        let mut e = demo();
        e.mmproj.as_mut().unwrap().path = "model.gguf".into();
        assert_eq!(catalog_files(&e, &e.variants[0]).unwrap().len(), 2)
    }
}

mod catalog {
    use super::*;
    #[test]
    fn family() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.target("family", false).unwrap().1.model_id(), "model")
    }
    #[test]
    fn variant() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.target("model", true).unwrap().0.id, "family")
    }
    #[test]
    fn exact_only() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.target("model", false).unwrap_err(), 404)
    }
    #[test]
    fn unknown() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.target("other", true).unwrap_err(), 404)
    }
    #[test]
    fn empty() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.target("", true).unwrap_err(), 400)
    }
    #[test]
    fn setup() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.quickstart(Some("family")).unwrap().0.id, "family")
    }
    #[test]
    fn setup_variant() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.quickstart(Some("model")).unwrap_err(), 404)
    }
    #[test]
    fn missing() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.deletion("absent").unwrap_err(), 404)
    }
    #[test]
    fn invalid() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.deletion("../model").unwrap_err(), 400)
    }
    #[test]
    fn family_not_file() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.deletion("family").unwrap_err(), 404)
    }
    #[test]
    fn model_files() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert_eq!(v.deletion("model").unwrap().models, ["model.gguf"])
    }
    #[test]
    fn asset() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert!(v
            .deletion("model")
            .unwrap()
            .assets
            .contains("companion.gguf"))
    }
    #[test]
    fn known() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        assert!(!v.deletion("model").unwrap().forget_sideload)
    }
    #[test]
    fn external() {
        let entries = [demo()];
        let b = budget();
        let inv = disk();
        let v = view(&entries, &b, &inv);
        let r = v.deletion("other").unwrap();
        assert!(r.forget_sideload);
        assert!(r.assets.is_empty())
    }
}

mod edge {
    use super::*;
    #[test]
    fn upgrade() {
        let mut e = demo();
        e.min_engine = "b1000000".into();
        assert_eq!(
            view(&[e], &budget(), &disk())
                .target("family", true)
                .unwrap_err(),
            409
        )
    }
    #[test]
    fn preload() {
        let mut e = demo();
        e.min_engine = "b1000000".into();
        assert!(view(&[e], &budget(), &disk()).target("model", true).is_ok())
    }
    #[test]
    fn empty() {
        let mut e = demo();
        e.variants.clear();
        assert_eq!(
            view(&[e], &budget(), &disk())
                .target("family", true)
                .unwrap_err(),
            409
        )
    }
    #[test]
    fn no_recommendation() {
        let mut e = demo();
        e.recommend = false;
        assert_eq!(
            view(&[e], &budget(), &disk()).quickstart(None).unwrap_err(),
            409
        )
    }
    #[test]
    fn shared() {
        let mut e = demo();
        let mut v = e.variants[0].clone();
        v.files[0].path = "other.gguf".into();
        e.variants.push(v);
        assert!(view(&[e], &budget(), &disk())
            .deletion("model")
            .unwrap()
            .assets
            .is_empty())
    }
    #[test]
    fn another_family() {
        let mut e = demo();
        e.variants[0].files[0].path = "other.gguf".into();
        assert!(view(&[demo(), e], &budget(), &disk())
            .deletion("model")
            .unwrap()
            .assets
            .is_empty())
    }
    #[test]
    fn unused() {
        let mut e = demo();
        e.variants[0].files[0].path = "unused.gguf".into();
        assert_eq!(
            view(&[demo(), e], &budget(), &disk())
                .deletion("model")
                .unwrap()
                .assets
                .len(),
            1
        )
    }
    #[test]
    fn absent_asset() {
        let mut e = demo();
        e.mmproj.as_mut().unwrap().path = "missing".into();
        assert!(view(&[e], &budget(), &disk())
            .deletion("model")
            .unwrap()
            .assets
            .is_empty())
    }
    #[test]
    fn shards() {
        let mut e = demo();
        e.mmproj = None;
        let inv = Inventory {
            files: [
                "model-00001-of-00002.gguf",
                "model-00002-of-00002.gguf",
                "model-other.gguf",
            ]
            .map(String::from)
            .into(),
            ..Default::default()
        };
        assert_eq!(
            view(&[e], &budget(), &inv)
                .deletion("model")
                .unwrap()
                .models
                .len(),
            2
        )
    }
}
