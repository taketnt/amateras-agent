#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::{
    agent::process_transport::Transport,
    hermes_cli::web_routers::{_common::ProfileSettings, models::*, save_gate::SaveGate},
};
use serde_json::{json, Value};
use std::cell::Cell;
use support::{get, put, request, Unavailable};
fn preset() -> Value {
    json!({"reference_models":[{"model":"one","provider":"source"}],"aggregator":{"model":"all","provider":"combine"}})
}
#[derive(Default)]
struct Catalog {
    refresh: Cell<bool>,
    busy: Cell<bool>,
    failed: Cell<bool>,
    usage: Cell<usize>,
}
impl ModelCatalog for Catalog {
    fn manifest(&self, refresh: bool) -> Result<Value, u16> {
        self.refresh.set(refresh);
        if self.failed.get() {
            return Err(503);
        }
        Ok(
            json!({"providers":{"openrouter":{"models":[{"id":"some/first"},{"id":"some/default","default":true}]}}}),
        )
    }
    fn capabilities(&self, _: &str, _: &str) -> Value {
        json!({"supports_tools":true,"supports_vision":false,"context_window":123,"model_family":"test","secret":"hidden"})
    }
    fn detected_context(&self, _: &str, _: &str, _: &str) -> u64 {
        8192
    }
    fn compatible(&self) -> bool {
        !self.busy.get()
    }
    fn picker_usage(&self, v: &mut Value) {
        self.usage.set(self.usage.get() + 1);
        v["usage"] = 1.into()
    }
    fn plugins(&self) -> Vec<Value> {
        vec![
            json!({"key":"detail","display_name":"Detail","description":"Hint","plugin":"test","inherit_from":"vision"}),
            json!({"key":"extra"}),
            json!({"key":"vision"}),
            json!({"key":"extra"}),
            json!({}),
        ]
    }
}
fn host<'a>(s: &'a dyn ProfileSettings, c: &'a Catalog) -> Models<'a> {
    Models {
        default_profile: "home",
        profiles: [(
            "home".into(),
            ModelProfile {
                settings: s,
                catalog: c,
            },
        )]
        .into(),
        writable: true,
    }
}
const MOA: &str = "model/moa";
const INFO: &str = "model/info";
const OPTIONS: &str = "model/options";
const AUX: &str = "model/auxiliary";
const DEFAULT: &str = "model/recommended-default";

mod metadata {
    use super::*;
    #[test]
    fn empty() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let v = get(&h, INFO).unwrap();
        assert_eq!(v["auto_context_length"], 0);
        assert_eq!(v["capabilities"], json!({}))
    }
    #[test]
    fn string() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v| v["model"] = "model-id".into()).unwrap();
        let v = get(&h, INFO).unwrap();
        assert_eq!(v["model"], "model-id");
        assert_eq!(v["provider"], "");
        assert_eq!(v["effective_context_length"], 8192)
    }
    #[test]
    fn name() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v| v["model"] = json!({"name":"legacy","provider":"p"}))
            .unwrap();
        let v = get(&h, INFO).unwrap();
        assert_eq!(v["model"], "legacy");
        assert_eq!(v["provider"], "p")
    }
    #[test]
    fn pin() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v| v["model"] = json!({"default":"m","context_length":42}))
            .unwrap();
        let v = get(&h, INFO).unwrap();
        assert_eq!(v["config_context_length"], 42);
        assert_eq!(v["effective_context_length"], 42);
        assert_eq!(v["auto_context_length"], 8192)
    }
    #[test]
    fn auto() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        for pin in [json!(false), json!(-2), json!(0), json!("bad")] {
            s.save(|v| v["model"] = json!({"default":"m","context_length":pin}))
                .unwrap();
            assert_eq!(get(&h, INFO).unwrap()["effective_context_length"], 8192)
        }
    }
    #[test]
    fn caps() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v| v["model"] = "m".into()).unwrap();
        let v = get(&h, INFO).unwrap();
        assert_eq!(v["capabilities"]["supports_tools"], true);
        assert_eq!(v["capabilities"]["supports_vision"], false);
        assert!(!v.to_string().contains("hidden"))
    }
    #[test]
    fn invalid() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v| *v = json!([])).unwrap();
        assert_eq!(get(&h, INFO), Err(503))
    }
    #[test]
    fn cross() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert_eq!(
            request(
                &h,
                "GET",
                "model/info?profile=other",
                Some("home"),
                Value::Null
            ),
            Err(403)
        )
    }
    #[test]
    fn missing() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert_eq!(get(&h, "model/info?profile=other"), Err(404))
    }
    #[test]
    fn offline() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let _ = h;
        assert_eq!(get(&host(&Unavailable(503), &c), INFO), Err(503))
    }
}

mod picker {
    use super::*;
    #[test]
    fn refresh() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        get(&h, "model/options?refresh=true").unwrap();
        assert!(c.refresh.get())
    }
    #[test]
    fn cached() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        get(&h, OPTIONS).unwrap();
        assert!(!c.refresh.get());
        assert_eq!(c.usage.get(), 0)
    }
    #[test]
    fn usage() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let v = get(&h, "model/options?picker_usage=true").unwrap();
        assert_eq!(v["usage"], 1);
        assert_eq!(c.usage.get(), 1)
    }
    #[test]
    fn include_all() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert!(
            !get(&h, "model/options?include_unconfigured=true").unwrap()["providers"]
                .as_array()
                .unwrap()
                .is_empty()
        )
    }
    #[test]
    fn explicit() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let v = get(
            &h,
            "model/options?include_unconfigured=true&explicit_only=true",
        )
        .unwrap();
        assert!(v["providers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["has_explicit_models"] == true))
    }
    #[test]
    fn invalid() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert_eq!(get(&h, "model/options?refresh=x"), Err(422))
    }
    #[test]
    fn skew() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        c.busy.set(true);
        assert_eq!(get(&h, "model/options?refresh=true"), Err(503));
        assert!(!c.refresh.get())
    }
    #[test]
    fn offline() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        c.failed.set(true);
        assert_eq!(get(&h, OPTIONS), Err(503))
    }
    #[test]
    fn recommend() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let v = get(&h, "model/recommended-default?provider=OpenRouter").unwrap();
        assert_eq!(
            v,
            json!({"provider":"openrouter","model":"some/default","free_tier":null})
        )
    }
    #[test]
    fn unknown() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert_eq!(
            get(&h, "model/recommended-default?provider=unknown").unwrap()["model"],
            ""
        )
    }
    #[test]
    fn empty() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert_eq!(get(&h, DEFAULT).unwrap()["model"], "")
    }
}

mod aux {
    use super::*;
    #[test]
    fn main() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert!(rows.is_array());
        assert_eq!(v["main"], json!({"provider":"p","model":"m"}))
    }
    #[test]
    fn order() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert_eq!(rows[0]["task"], "vision");
        assert_eq!(rows[AUXILIARY_TASKS.len()]["task"], "detail")
    }
    #[test]
    fn dedup() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert_eq!(rows.as_array().unwrap().len(), AUXILIARY_TASKS.len() + 2)
    }
    #[test]
    fn local() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert_eq!(rows[0]["local_endpoint"], true);
        assert_eq!(rows[1]["local_endpoint"], false)
    }
    #[test]
    fn effort() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert_eq!(rows[0]["reasoning_effort"], "low");
        assert!(rows[1]["reasoning_effort"].is_null())
    }
    #[test]
    fn defaults() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert_eq!(rows[1]["provider"], "auto");
        assert_eq!(rows[1]["model"], "")
    }
    #[test]
    fn plugin() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        let r = &rows[AUXILIARY_TASKS.len()];
        assert_eq!(r["label"], "Detail");
        assert_eq!(r["hint"], "Hint");
        assert_eq!(r["plugin"], "test")
    }
    #[test]
    fn inherited() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        let r = &rows[AUXILIARY_TASKS.len()];
        assert_eq!(r["effective"]["model"], "v");
        assert_eq!(r["model"], "")
    }
    #[test]
    fn unlinked() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        let r = &rows[AUXILIARY_TASKS.len() + 1];
        assert!(r.get("effective").is_none());
        assert_eq!(r["label"], "extra")
    }
    #[test]
    fn secret() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert!(!rows.to_string().contains("hidden"))
    }
    #[test]
    fn pinned() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert_eq!(rows[0]["model"], "v");
        s.save(|v| v["auxiliary"]["detail"] = json!({"model":"local"}))
            .unwrap();
        assert_eq!(
            get(&h, AUX).unwrap()["tasks"][AUXILIARY_TASKS.len()]["effective"]["model"],
            "local"
        )
    }
    #[test]
    fn external() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v|*v=json!({"model":{"provider":"p","default":"m"},"auxiliary":{"vision":{"provider":"custom","model":"v","base_url":"http://localhost:8080","reasoning_effort":"low","token":"hidden"}}})).unwrap();
        let v = get(&h, AUX).unwrap();
        let rows = &v["tasks"];
        assert_eq!(rows[0]["local_endpoint"], true);
        let result = auxiliary(&s.load().unwrap(), &[], |_, _| Transport {
            external_process: true,
            local_endpoint: true,
        });
        assert_eq!(result["tasks"][0]["local_endpoint"], false)
    }
}

mod writes {
    use super::*;
    #[test]
    fn legacy() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let v = put(&h, MOA, preset()).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["default_preset"], "default");
        assert_eq!(v["aggregator"], preset()["aggregator"])
    }
    #[test]
    fn named() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let v = put(
            &h,
            MOA,
            json!({"presets":{"a":preset(),"b":preset()},"default_preset":"b","active_preset":"a"}),
        )
        .unwrap();
        assert_eq!(v["default_preset"], "b");
        assert_eq!(v["active_preset"], "a")
    }
    #[test]
    fn preserve_privacy() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v| v["moa"] = json!({"privacy_filter":"full"}))
            .unwrap();
        let mut body = preset();
        body["privacy_filter"] = "off".into();
        assert_eq!(put(&h, MOA, body).unwrap()["privacy_filter"], "full")
    }
    #[test]
    fn prevent_privacy() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["privacy_filter"] = "full".into();
        assert_eq!(put(&h, MOA, body).unwrap()["privacy_filter"], "off")
    }
    #[test]
    fn delete_named() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        put(&h, MOA, json!({"presets":{"a":preset(),"b":preset()}})).unwrap();
        put(&h, MOA, json!({"presets":{"b":preset()}})).unwrap();
        assert!(s.load().unwrap()["moa"]["presets"].get("a").is_none())
    }
    #[test]
    fn preserve_named() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        put(
            &h,
            MOA,
            json!({"presets":{"a":preset(),"b":preset()},"default_preset":"a","active_preset":"b"}),
        )
        .unwrap();
        let mut update = preset();
        update["aggregator"]["model"] = "changed".into();
        put(&h, MOA, update).unwrap();
        let v = get(&h, MOA).unwrap();
        assert_eq!(v["presets"]["a"]["aggregator"]["model"], "changed");
        assert_eq!(v["presets"]["b"]["aggregator"]["model"], "all");
        assert_eq!(v["active_preset"], "b");
        assert!(v["presets"].get("default").is_none())
    }
    #[test]
    fn metadata() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        s.save(|v| v["moa"] = json!({"presets":{"a":{"notes":"keep"}}}))
            .unwrap();
        put(&h, MOA, json!({"presets":{"a":preset()}})).unwrap();
        assert_eq!(s.load().unwrap()["moa"]["presets"]["a"]["notes"], "keep")
    }
    #[test]
    fn readonly() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut h = h;
        h.writable = false;
        assert_eq!(put(&h, MOA, preset()), Err(403));
        assert!(get(&h, MOA).is_ok())
    }
    #[test]
    fn profile() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let other = SaveGate::new(json!({}));
        let mut h = h;
        h.profiles.insert(
            "other".into(),
            ModelProfile {
                settings: &other,
                catalog: &c,
            },
        );
        let mut body = preset();
        body["profile"] = "other".into();
        put(&h, MOA, body).unwrap();
        assert!(other.load().unwrap()["moa"].is_object());
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn forbidden() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["profile"] = "other".into();
        assert_eq!(request(&h, "PUT", MOA, Some("home"), body), Err(403))
    }
    #[test]
    fn missing() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert_eq!(put(&h, MOA, json!({})), Err(422))
    }
    #[test]
    fn invalid_slot() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["reference_models"][0]["provider"] = "moa".into();
        assert_eq!(put(&h, MOA, body), Err(422));
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn incomplete() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["aggregator"] = json!({"provider":"only"});
        assert_eq!(put(&h, MOA, body), Err(422))
    }
    #[test]
    fn invalid_preset() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        assert_eq!(
            put(&h, MOA, json!({"presets":{"good":preset(),"bad":{}}})),
            Err(422)
        );
        assert_eq!(s.load().unwrap(), json!({}))
    }
    #[test]
    fn policy() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["degraded_reference_policy"] = "invalid".into();
        assert_eq!(put(&h, MOA, body), Err(422))
    }
    #[test]
    fn timeout() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["reference_timeout"] = 0.into();
        assert_eq!(put(&h, MOA, body), Err(422))
    }
    #[test]
    fn temperature() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["reference_temperature"] = json!(0.5);
        put(&h, MOA, body).unwrap();
        assert_eq!(get(&h, MOA).unwrap()["reference_temperature"], 0.5)
    }
    #[test]
    fn fanout() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let mut body = preset();
        body["fanout"] = "every_n:3".into();
        put(&h, MOA, body).unwrap();
        assert_eq!(get(&h, MOA).unwrap()["fanout"], "every_n:3")
    }
    #[test]
    fn round_trip() {
        let c = Catalog::default();
        let s = SaveGate::new(json!({}));
        let h = host(&s, &c);
        let before = get(&h, MOA).unwrap();
        put(&h, MOA, before.clone()).unwrap();
        assert_eq!(get(&h, MOA).unwrap(), before)
    }
}

mod errors {
    use super::*;
    #[test]
    fn status_409() {
        let c = Catalog::default();
        assert_eq!(put(&host(&Unavailable(409), &c), MOA, preset()), Err(409))
    }
    #[test]
    fn status_500() {
        let c = Catalog::default();
        assert_eq!(put(&host(&Unavailable(500), &c), MOA, preset()), Err(500))
    }
    #[test]
    fn status_503() {
        let c = Catalog::default();
        assert_eq!(put(&host(&Unavailable(503), &c), MOA, preset()), Err(503))
    }
}
