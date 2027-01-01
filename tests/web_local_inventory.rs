#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::hermes_cli::{
    local_runtime::{
        catalog::{packaged_catalog, CatalogEntry},
        estimator::HardwareBudget,
        hardware::NvidiaSample,
        hf_browse::{BrowseHost, Browser},
    },
    web_routers::{_common::ProfileSettings, local_models::*},
};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
    time::Duration,
};
use support::{get, put, request, Unavailable};
const ROOT: &str = "local-models/status";
const HW: &str = "local-models/hardware";
const CAT: &str = "local-models/catalog";
const SEARCH: &str = "local-models/search?q=tiny";
const FILES: &str = "local-models/search/files?repo=team%2Fdemo";
struct Reader {
    plan: HardwareBudget,
    entries: Vec<CatalogEntry>,
    inventory: Inventory,
    cache: Mutex<Browser>,
    requested: RefCell<Vec<String>>,
    permission: Cell<bool>,
    network: Cell<bool>,
    broken: Cell<bool>,
    calls: Cell<u32>,
    tag: String,
}
impl Reader {
    fn new() -> Self {
        let mut entries = packaged_catalog().unwrap();
        entries.truncate(1);
        Self {
            plan: HardwareBudget {
                usable_vram_bytes: 128 << 30,
                total_device_bytes: 128 << 30,
                ..Default::default()
            },
            entries,
            inventory: Inventory::default(),
            cache: Mutex::default(),
            requested: RefCell::default(),
            permission: Cell::new(true),
            network: Cell::new(true),
            broken: Cell::default(),
            calls: Cell::default(),
            tag: "b999999".into(),
        }
    }
    fn stage(&mut self) {
        let e = &self.entries[0];
        let v = &e.variants[0];
        self.inventory.staged.insert(v.model_id().into());
        self.inventory
            .files
            .extend(v.files.iter().map(|f| f.local_name().to_string()));
        self.inventory.assets.extend(
            e.mmproj
                .iter()
                .chain(e.mtp_head.iter())
                .map(|f| f.local_name().to_string()),
        );
    }
}
impl BrowseHost for Reader {
    fn authorize(&self, url: &str) -> bool {
        self.permission.get() && url.starts_with("https://huggingface.co/api/models")
    }
    fn get_json(&self, url: &str, _: &str, _: Duration) -> Result<Value, String> {
        self.requested.borrow_mut().push(url.to_owned());
        if self.broken.get() {
            return Err("private detail".into());
        }
        if url.contains("/tree/") {
            return Ok(
                json!([{"path":"tiny-Q4_K_M.gguf","size":12},{"path":"mmproj.gguf","size":1},{"path":"bad.txt"},{"path":"big-00002-of-00002.gguf","size":5},{"path":"big-00001-of-00002.gguf","size":20},{"path":"../unsafe.gguf"}]),
            );
        }
        Ok(
            json!([{"id":"team/demo","likes":42,"downloads":"12","gated":"manual","lastModified":"today","secret":"private"},{"id":"../bad"},{"id":"NousResearch/blocked"}]),
        )
    }
}
impl ModelReader for Reader {
    fn status(&self) -> Result<RuntimeStatus, u16> {
        if self.broken.get() {
            return Err(503);
        }
        Ok(RuntimeStatus {
            config: json!({"model":{"provider":"llamacpp","default":"demo","api_key":"hidden"},"local_runtime":{"enabled":true}}),
            configured_tag: self.tag.clone(),
            installed: Some(("cpu".into(), "b12".into())),
            endpoint: Some("http://127.0.0.1:9090".into()),
            models_dir: "models".into(),
            ..Default::default()
        })
    }
    fn hardware(&self) -> Result<Value, u16> {
        self.calls.set(self.calls.get() + 1);
        if self.broken.get() {
            return Err(503);
        }
        Ok(hardware_view(
            &HardwareBudget {
                cpu_engine: true,
                usable_vram_bytes: 200,
                ..Default::default()
            },
            900,
            200,
            None,
        ))
    }
    fn catalog(&self) -> Result<CatalogView<'_>, u16> {
        if self.broken.get() {
            return Err(503);
        }
        Ok(CatalogView {
            entries: &self.entries,
            budget: &self.plan,
            backend: "auto",
            tag: &self.tag,
            inventory: &self.inventory,
        })
    }
    fn browser(&self) -> Option<(&Mutex<Browser>, &dyn BrowseHost)> {
        if self.network.get() {
            Some((&self.cache, self))
        } else {
            None
        }
    }
}
fn host(p: &Reader) -> ModelViews<'_> {
    ModelViews {
        default_profile: "a",
        profiles: [("a".into(), p as &dyn ModelReader)].into(),
    }
}
fn row(p: &Reader) -> Value {
    get(&host(p), CAT).unwrap()["models"][0].clone()
}

mod api {
    use super::*;
    #[test]
    fn enabled() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["enabled"], json!(true))
    }
    #[test]
    fn tag() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["tag"], json!("b12"))
    }
    #[test]
    fn configured() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["configured_tag"], json!("b999999"))
    }
    #[test]
    fn installed() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["runtime_installed"], json!(true))
    }
    #[test]
    fn update() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["update_available"], json!(true))
    }
    #[test]
    fn backend() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["runtime_backend"], json!("cpu"))
    }
    #[test]
    fn running() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["server_running"], json!(true))
    }
    #[test]
    fn active() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["active_model_id"], json!("demo"))
    }
    #[test]
    fn directory() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["models_dir"], json!("models"))
    }
    #[test]
    fn base() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(
            get(&h, ROOT).unwrap()["server_base_url"],
            json!("http://127.0.0.1:9090")
        )
    }
    #[test]
    fn empty() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, ROOT).unwrap()["models"], json!([]))
    }
    #[test]
    fn isolated() {
        let p = Reader::new();
        let h = host(&p);
        get(&h, ROOT).unwrap();
        assert_eq!(p.calls.get(), 0);
        assert!(p.requested.borrow().is_empty())
    }
    #[test]
    fn private() {
        let p = Reader::new();
        let h = host(&p);
        assert!(!get(&h, ROOT).unwrap().to_string().contains("hidden"))
    }
    #[test]
    fn live() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, HW).unwrap()["vram_usable_bytes"], 200);
        assert_eq!(p.calls.get(), 1)
    }
    #[test]
    fn no_sample() {
        let p = Reader::new();
        let h = host(&p);
        assert!(get(&h, HW).unwrap()["gpu_name"].is_null())
    }
    #[test]
    fn failure() {
        let p = Reader::new();
        let h = host(&p);
        p.broken.set(true);
        for path in [ROOT, HW, CAT] {
            assert_eq!(get(&h, path), Err(503))
        }
    }
    #[test]
    fn foreign() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(
            request(
                &h,
                "GET",
                "local-models/status?profile=b",
                Some("a"),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn missing() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, "local-models/catalog?profile=unknown"), Err(404))
    }
    #[test]
    fn invalid() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, "local-models/hardware?profile=all"), Err(403))
    }
    #[test]
    fn readonly() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(put(&h, "config", json!({"config":{}})), Err(403));
        assert_eq!(Unavailable(503).load(), Err(503))
    }
    #[test]
    fn unrelated() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, "local-models/jobs"), Err(403))
    }
    #[test]
    fn cpu() {
        let p = Reader::new();
        let h = host(&p);
        let gpu = NvidiaSample {
            gpu_name: "test".into(),
            used_bytes: 22,
            total_bytes: 33,
            free_bytes: 11,
            gpu_pci_id: None,
            gpu_util_percent: 50,
        };
        let b = HardwareBudget {
            cpu_engine: true,
            usable_vram_bytes: 200,
            ..Default::default()
        };
        assert_eq!(
            hardware_view(&b, 900, 200, Some(&gpu)),
            get(&h, HW).unwrap()
        )
    }
}

mod curated {
    use super::*;
    #[test]
    fn label() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["display_name"], e.display_name)
    }
    #[test]
    fn description() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["description"], e.description)
    }
    #[test]
    fn native() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["native_context"], e.n_ctx_train)
    }
    #[test]
    fn window_label() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["native_context_label"], context_label(e.n_ctx_train))
    }
    #[test]
    fn fit() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["fits"], true)
    }
    #[test]
    fn size() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(
            v["size_bytes"],
            e.download_bytes(e.variants.last().unwrap())
        )
    }
    #[test]
    fn quant() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["quant"], e.variants.last().unwrap().quant)
    }
    #[test]
    fn validated() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["quant_validated"], e.variants.last().unwrap().validated)
    }
    #[test]
    fn model() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["model_id"], e.variants.last().unwrap().model_id())
    }
    #[test]
    fn count() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["variant_count"], e.variants.len())
    }
    #[test]
    fn vision() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["vision"], e.mmproj.is_some())
    }
    #[test]
    fn mtp() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["mtp"], e.mtp_capable())
    }
    #[test]
    fn absent() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["downloaded"], false);
        assert!(v["downloaded_quant"].is_null())
    }
    #[test]
    fn explain() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert!(!v["fit_summary"].as_str().unwrap().is_empty());
        assert!(v["quant_reason"].is_string())
    }
    #[test]
    fn offline() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert!(p.requested.borrow().is_empty());
        assert_eq!(p.calls.get(), 0)
    }
    #[test]
    fn spill() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(v["spilled"], false)
    }
    #[test]
    fn window() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert!(v["start_window"].as_u64().unwrap() > 0)
    }
    #[test]
    fn actual() {
        let p = Reader::new();
        let v = row(&p);
        let e = &p.entries[0];
        assert_eq!(v["id"], e.id);
        assert_eq!(
            v["start_window_label"],
            context_label(v["start_window"].as_u64().unwrap())
        )
    }
}

mod machine {
    use super::*;
    #[test]
    fn budget() {
        let mut p = Reader::new();
        p.plan = HardwareBudget::default();
        let r = row(&p);
        assert_eq!(r["fits"], false);
        assert!(r["fit_detail"].is_string());
        assert!(r.get("model_id").is_none())
    }
    #[test]
    fn minimum() {
        let mut p = Reader::new();
        p.entries[0].min_engine = "b1000000".into();
        let v = row(&p);
        assert_eq!(v["needs_engine"], true);
        assert_eq!(v["recommended"], false)
    }
    #[test]
    fn no_minimum() {
        let mut p = Reader::new();
        p.entries[0].min_engine.clear();
        assert!(row(&p)["min_engine"].is_null())
    }
    #[test]
    fn unsupported() {
        let mut p = Reader::new();
        p.entries[0].recommend = false;
        assert!(!row(&p)["recommended"].as_bool().unwrap())
    }
    #[test]
    fn none() {
        let mut p = Reader::new();
        p.entries.clear();
        assert_eq!(get(&host(&p), CAT), Ok(json!({"models":[]})))
    }
    #[test]
    fn staged() {
        let mut p = Reader::new();
        p.stage();
        assert_eq!(row(&p)["downloaded"], true)
    }
    #[test]
    fn partial() {
        let mut p = Reader::new();
        p.stage();
        p.inventory.files.clear();
        assert_eq!(row(&p)["downloaded"], false)
    }
    #[test]
    fn missing_id() {
        let mut p = Reader::new();
        p.stage();
        p.inventory.staged.clear();
        assert_eq!(row(&p)["downloaded"], false)
    }
    #[test]
    fn quant() {
        let mut p = Reader::new();
        p.stage();
        assert_eq!(row(&p)["downloaded_quant"], p.entries[0].variants[0].quant)
    }
    #[test]
    fn identifier() {
        let mut p = Reader::new();
        p.stage();
        assert_eq!(
            row(&p)["downloaded_model_id"],
            p.entries[0].variants[0].model_id()
        )
    }
    #[test]
    fn projector() {
        let mut p = Reader::new();
        p.entries[0].mmproj = Some(p.entries[0].variants[0].files[0].clone());
        p.stage();
        p.inventory.assets.clear();
        assert_eq!(row(&p)["downloaded"], false)
    }
    #[test]
    fn head() {
        let mut p = Reader::new();
        p.entries[0].mtp_head = Some(p.entries[0].variants[0].files[0].clone());
        p.stage();
        p.inventory.assets.clear();
        assert_eq!(row(&p)["downloaded"], false)
    }
    #[test]
    fn optional() {
        let mut p = Reader::new();
        p.entries[0].draft = Some(p.entries[0].variants[0].files[0].clone());
        p.stage();
        assert_eq!(row(&p)["downloaded"], true)
    }
    #[test]
    fn all_visible() {
        let mut p = Reader::new();
        p.entries = packaged_catalog().unwrap();
        p.plan = HardwareBudget::default();
        assert_eq!(
            get(&host(&p), CAT).unwrap()["models"]
                .as_array()
                .unwrap()
                .len(),
            p.entries.len()
        )
    }
    #[test]
    fn recommended() {
        let mut p = Reader::new();
        p.entries = packaged_catalog().unwrap();
        let v = get(&host(&p), CAT).unwrap();
        let picks = v["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["recommended"] == true)
            .collect::<Vec<_>>();
        assert_eq!(picks.len(), 1);
        assert!(picks[0]["recommended_reason"].is_string())
    }
}

mod browse {
    use super::*;
    #[test]
    fn repo() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(
            get(&h, SEARCH).unwrap()["hits"][0]["repo"],
            json!("team/demo")
        )
    }
    #[test]
    fn stars() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, SEARCH).unwrap()["hits"][0]["likes"], json!(42))
    }
    #[test]
    fn downloads() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, SEARCH).unwrap()["hits"][0]["downloads"], json!(12))
    }
    #[test]
    fn gated() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, SEARCH).unwrap()["hits"][0]["gated"], json!(true))
    }
    #[test]
    fn updated() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(
            get(&h, SEARCH).unwrap()["hits"][0]["updated"],
            json!("today")
        )
    }
    #[test]
    fn filter() {
        let p = Reader::new();
        let h = host(&p);
        let v = get(&h, SEARCH).unwrap();
        assert_eq!(v["hits"].as_array().unwrap().len(), 1);
        assert!(!v.to_string().contains("private"))
    }
    #[test]
    fn limit() {
        let p = Reader::new();
        let h = host(&p);
        get(&h, &format!("{SEARCH}&limit=999")).unwrap();
        assert!(p.requested.borrow()[0].ends_with("limit=50"))
    }
    #[test]
    fn default_limit() {
        let p = Reader::new();
        let h = host(&p);
        get(&h, SEARCH).unwrap();
        assert!(p.requested.borrow()[0].ends_with("limit=20"))
    }
    #[test]
    fn quote() {
        let p = Reader::new();
        let h = host(&p);
        get(&h, "local-models/search?q=hi%20there").unwrap();
        assert!(p.requested.borrow()[0].contains("hi%20there"))
    }
    #[test]
    fn blank() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, "local-models/search?q=%20"), Ok(json!({"hits":[]})));
        assert!(p.requested.borrow().is_empty())
    }
    #[test]
    fn missing() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, "local-models/search"), Err(422))
    }
    #[test]
    fn disabled() {
        let p = Reader::new();
        let h = host(&p);
        p.network.set(false);
        assert_eq!(get(&h, SEARCH), Err(403))
    }
    #[test]
    fn denied() {
        let p = Reader::new();
        let h = host(&p);
        p.permission.set(false);
        assert_eq!(get(&h, SEARCH), Err(502));
        assert!(p.requested.borrow().is_empty())
    }
    #[test]
    fn failed() {
        let p = Reader::new();
        let h = host(&p);
        p.broken.set(true);
        assert_eq!(get(&h, SEARCH), Err(502))
    }
    #[test]
    fn cache() {
        let p = Reader::new();
        let h = host(&p);
        get(&h, SEARCH).unwrap();
        get(&h, SEARCH).unwrap();
        assert_eq!(p.requested.borrow().len(), 1);
    }
    #[test]
    fn cache_denied() {
        let p = Reader::new();
        let h = host(&p);
        get(&h, SEARCH).unwrap();
        p.permission.set(false);
        assert_eq!(get(&h, SEARCH), Err(502))
    }
    #[test]
    fn files() {
        let p = Reader::new();
        let h = host(&p);
        let v = get(&h, FILES).unwrap();
        assert_eq!(v["files"].as_array().unwrap().len(), 2);
        assert_eq!(v["files"][0]["total_bytes"], 25)
    }
    #[test]
    fn parts() {
        let p = Reader::new();
        let h = host(&p);
        let v = get(&h, FILES).unwrap();
        assert_eq!(
            v["files"][0]["paths"],
            json!(["big-00001-of-00002.gguf", "big-00002-of-00002.gguf"])
        )
    }
    #[test]
    fn price() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, FILES).unwrap()["files"][1]["fit"], "fits-gpu")
    }
    #[test]
    fn no_files() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, "local-models/search/files"), Err(422))
    }
    #[test]
    fn bad_repo() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(get(&h, "local-models/search/files?repo=a/b/c"), Err(502));
        assert!(p.requested.borrow().is_empty())
    }
    #[test]
    fn blocked() {
        let p = Reader::new();
        let h = host(&p);
        assert_eq!(
            get(&h, "local-models/search/files?repo=NousResearch/hidden"),
            Err(502)
        );
        assert!(p.requested.borrow().is_empty())
    }
}
