#[path = "web_settings/tools.rs"]
mod fixture;
#[path = "web_settings/request.rs"]
mod support;
use amateras_agent::{
    hermes_cli::web_routers::{
        _common::ProfileSettings, save_gate::SaveGate, tools::ToolEnvironment,
    },
    tools::toolsets::Toolsets,
};
use fixture::dashboard;
use serde_json::{json, Value};
use support::{get, put, request, Unavailable};
struct Env;
impl ToolEnvironment for Env {
    fn present(&self, key: &str) -> bool {
        matches!(key, "ALIAS" | "EXA_API_KEY")
    }
}

mod listing {
    use super::*;
    #[test]
    fn available() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let rows = get(&h, "tools/toolsets").unwrap();
        let find = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == id)
                .unwrap()
        };
        assert_eq!(find("web")["available"], true);
        assert_eq!(find("file")["enabled"], false)
    }
    #[test]
    fn tools() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let rows = get(&h, "tools/toolsets").unwrap();
        let find = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == id)
                .unwrap()
        };
        assert_eq!(find("web")["tools"], json!(["web_extract", "web_search"]))
    }
    #[test]
    fn platform() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let rows = get(&h, "tools/toolsets").unwrap();
        let find = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == id)
                .unwrap()
        };
        assert_eq!(find("file")["platform"], "cli");
        assert_eq!(find("web")["platform_label"], "CLI")
    }
    #[test]
    fn labels() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let rows = get(&h, "tools/toolsets").unwrap();
        let find = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == id)
                .unwrap()
        };
        assert_eq!(find("web")["description"], "Manage web");
        assert_eq!(find("web")["label"], "WEB")
    }
    #[test]
    fn voice() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let rows = get(&h, "tools/toolsets").unwrap();
        let find = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == id)
                .unwrap()
        };
        assert_eq!(find("stt")["enabled"], true)
    }
    #[test]
    fn ready() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let rows = get(&h, "tools/toolsets").unwrap();
        let find = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == id)
                .unwrap()
        };
        assert_eq!(find("web")["configured"], true);
        assert_eq!(find("browser")["configured"], false)
    }
    #[test]
    fn no_category() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let rows = get(&h, "tools/toolsets").unwrap();
        let find = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["name"] == id)
                .unwrap()
        };
        assert_eq!(find("file")["configured"], true)
    }
}

mod config {
    use super::*;
    #[test]
    fn hidden() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["providers"].as_array().unwrap().len(), 1);
        assert!(!v.to_string().contains("HIDDEN"))
    }
    #[test]
    fn credentials() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert!(!v.to_string().contains("never_return"))
    }
    #[test]
    fn active() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["active_provider"], "Exa");
        assert_eq!(v["providers"][0]["is_active"], true)
    }
    #[test]
    fn keys() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["selection_keys"], json!(["web.backend"]))
    }
    #[test]
    fn capabilities() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(
            v["providers"][0]["capabilities"],
            json!(["search", "extract"])
        )
    }
    #[test]
    fn split() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["active_search_backend"], "exa");
        assert_eq!(v["active_extract_backend"], "exa")
    }
    #[test]
    fn ready() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["providers"][0]["status"], "ready")
    }
    #[test]
    fn meta() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["providers"][0]["tag"], "Search");
        assert_eq!(v["providers"][0]["badge"], "Cloud")
    }
    #[test]
    fn prompt() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["providers"][0]["env_vars"][0]["prompt"], "Access");
        assert_eq!(v["providers"][0]["env_vars"][1]["prompt"], "CUSTOM")
    }
    #[test]
    fn presence() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["providers"][0]["env_vars"][0]["is_set"], true);
        assert_eq!(v["providers"][0]["alt_env_vars"][0]["is_set"], false)
    }
}

mod image_gen {
    use super::*;
    #[test]
    fn current() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        assert_eq!(get(&h, &format!("{p}/models")).unwrap()["current"], "pro")
    }
    #[test]
    fn other() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        let rows = get(&h, &format!("{p}/models?provider=Two")).unwrap();
        assert_eq!(rows["current"], "fast");
        assert_eq!(rows["plugin"], "beta")
    }
    #[test]
    fn unknown() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        assert_eq!(
            get(&h, &format!("{p}/models?provider=Missing")).unwrap()["has_models"],
            false
        )
    }
    #[test]
    fn meta() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        let m = get(&h, &format!("{p}/models")).unwrap();
        assert_eq!(
            m["models"][0],
            json!({"id":"fast","display":"Quick","speed":"rapid","price":"low","strengths":"draft"})
        );
        assert_eq!(m["models"][1]["display"], "pro");
        assert!(!m.to_string().contains("never_return"))
    }
    #[test]
    fn auth() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        assert_eq!(
            get(&h, &format!("{p}/config")).unwrap()["providers"][1]["status"],
            "needs_auth"
        )
    }
    #[test]
    fn select() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        let r = put(&h, &format!("{p}/model"), json!({"model":" fast "})).unwrap();
        assert_eq!(r["plugin"], "alpha");
        assert_eq!(s.load().unwrap()["image_gen"]["model"], "fast")
    }
    #[test]
    fn explicit() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        assert_eq!(
            put(
                &h,
                &format!("{p}/model"),
                json!({"model":"pro","provider":"Two"})
            )
            .unwrap()["plugin"],
            "beta"
        );
        assert_eq!(s.load().unwrap()["image_gen"]["provider"], "alpha")
    }
    #[test]
    fn reject() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        for m in ["", "unknown", "FAST"] {
            assert_eq!(put(&h, &format!("{p}/model"), json!({"model":m})), Err(400))
        }
    }
    #[test]
    fn provider() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/image_gen";
        let r = put(&h, &format!("{p}/provider"), json!({"provider":"Two"})).unwrap();
        assert_eq!(r["written"], json!({"image_gen.provider":"beta"}));
        assert_eq!(
            get(&h, &format!("{p}/config")).unwrap()["active_provider"],
            "Two"
        )
    }
}

mod video_gen {
    use super::*;
    #[test]
    fn current() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        assert_eq!(get(&h, &format!("{p}/models")).unwrap()["current"], "pro")
    }
    #[test]
    fn other() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        let rows = get(&h, &format!("{p}/models?provider=Two")).unwrap();
        assert_eq!(rows["current"], "fast");
        assert_eq!(rows["plugin"], "beta")
    }
    #[test]
    fn unknown() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        assert_eq!(
            get(&h, &format!("{p}/models?provider=Missing")).unwrap()["has_models"],
            false
        )
    }
    #[test]
    fn meta() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        let m = get(&h, &format!("{p}/models")).unwrap();
        assert_eq!(
            m["models"][0],
            json!({"id":"fast","display":"Quick","speed":"rapid","price":"low","strengths":"draft"})
        );
        assert_eq!(m["models"][1]["display"], "pro");
        assert!(!m.to_string().contains("never_return"))
    }
    #[test]
    fn auth() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        assert_eq!(
            get(&h, &format!("{p}/config")).unwrap()["providers"][1]["status"],
            "needs_auth"
        )
    }
    #[test]
    fn select() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        let r = put(&h, &format!("{p}/model"), json!({"model":" fast "})).unwrap();
        assert_eq!(r["plugin"], "alpha");
        assert_eq!(s.load().unwrap()["video_gen"]["model"], "fast")
    }
    #[test]
    fn explicit() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        assert_eq!(
            put(
                &h,
                &format!("{p}/model"),
                json!({"model":"pro","provider":"Two"})
            )
            .unwrap()["plugin"],
            "beta"
        );
        assert_eq!(s.load().unwrap()["video_gen"]["provider"], "alpha")
    }
    #[test]
    fn reject() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        for m in ["", "unknown", "FAST"] {
            assert_eq!(put(&h, &format!("{p}/model"), json!({"model":m})), Err(400))
        }
    }
    #[test]
    fn provider() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let p = "tools/toolsets/video_gen";
        let r = put(&h, &format!("{p}/provider"), json!({"provider":"Two"})).unwrap();
        assert_eq!(r["written"], json!({"video_gen.provider":"beta"}));
        assert_eq!(
            get(&h, &format!("{p}/config")).unwrap()["active_provider"],
            "Two"
        )
    }
}

mod actions {
    use super::*;
    #[test]
    fn enable() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        put(&h, "tools/toolsets/file", json!({"enabled":true})).unwrap();
        assert_eq!(
            s.load().unwrap()["platform_toolsets"],
            json!({"cli":["file","web"],"cron":["file"]})
        )
    }
    #[test]
    fn disable() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        put(&h, "tools/toolsets/web", json!({"enabled":false})).unwrap();
        assert_eq!(s.load().unwrap()["platform_toolsets"]["cli"], json!([]))
    }
    #[test]
    fn speech() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        put(&h, "tools/toolsets/stt", json!({"enabled":false})).unwrap();
        assert_eq!(s.load().unwrap()["stt"]["enabled"], false);
        assert_eq!(
            s.load().unwrap()["platform_toolsets"]["cli"],
            json!(["web"])
        )
    }
    #[test]
    fn auto() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            get(&h, "tools/toolsets/stt/config").unwrap()["stt_auto_provider"],
            "local"
        )
    }
    #[test]
    fn marker() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            get(&h, "tools/toolsets/tts/config").unwrap()["providers"][0]["tts_provider"],
            "speaker"
        )
    }
    #[test]
    fn file() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            get(&h, "tools/toolsets/file/config").unwrap()["has_category"],
            false
        )
    }
    #[test]
    fn browser() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            get(&h, "tools/toolsets/browser/config").unwrap()["providers"][0]["status"],
            "needs_setup"
        )
    }
    #[test]
    fn unknown() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(get(&h, "tools/toolsets/missing/config"), Err(400))
    }
    #[test]
    fn no_models() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            put(&h, "tools/toolsets/web/model", json!({"model":"fast"})),
            Err(400)
        )
    }
    #[test]
    fn hidden() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        for id in ["Private", "Login", "Other"] {
            assert_eq!(
                put(&h, "tools/toolsets/web/provider", json!({"provider":id})),
                Err(400)
            )
        }
    }
    #[test]
    fn split() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let r = put(
            &h,
            "tools/toolsets/web/provider",
            json!({"provider":"Exa","capability":"extract"}),
        )
        .unwrap();
        assert_eq!(r["written"], json!({"web.extract_backend":"exa"}));
        assert_eq!(r["capability"], "extract")
    }
    #[test]
    fn scope() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            request(&h, "GET", "tools/toolsets", Some("other"), Value::Null),
            Err(404)
        )
    }
    #[test]
    fn cross() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            request(
                &h,
                "PUT",
                "tools/toolsets/web",
                Some("home"),
                json!({"enabled":false,"profile":"other"})
            ),
            Err(403)
        )
    }
    #[test]
    fn readonly() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        let mut h = h;
        h.writable = false;
        assert_eq!(
            put(&h, "tools/toolsets/web", json!({"enabled":false})),
            Err(403)
        )
    }
    #[test]
    fn missing() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(put(&h, "tools/toolsets/web", json!({})), Err(422))
    }
    #[test]
    fn unsupported() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(
            json!({"platform_toolsets":{"cli":["web"],"cron":["file"]},"web":{"backend":"exa","api_key":"never_return"},"image_gen":{"provider":"alpha","model":"pro"},"video_gen":{"provider":"alpha","model":"pro"}}),
        );
        let h = dashboard(&s, &t, &Env);
        assert_eq!(
            put(
                &h,
                "tools/toolsets/web/provider",
                json!({"provider":"Exa","capability":"voice"})
            ),
            Err(400)
        )
    }
}

mod provider_errors {
    use super::*;
    #[test]
    fn managed() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/web/provider",
                json!({"provider":"Exa"}),
            )
        };
        assert_eq!(apply(409), Err(409))
    }
    #[test]
    fn load() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/web/provider",
                json!({"provider":"Exa"}),
            )
        };
        assert_eq!(apply(503), Err(503))
    }
    #[test]
    fn save() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/web/provider",
                json!({"provider":"Exa"}),
            )
        };
        assert_eq!(apply(500), Err(500))
    }
}

mod model_errors {
    use super::*;
    #[test]
    fn managed() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/image_gen/model",
                json!({"model":"fast","provider":"One"}),
            )
        };
        assert_eq!(apply(409), Err(409))
    }
    #[test]
    fn load() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/image_gen/model",
                json!({"model":"fast","provider":"One"}),
            )
        };
        assert_eq!(apply(503), Err(503))
    }
    #[test]
    fn save() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/image_gen/model",
                json!({"model":"fast","provider":"One"}),
            )
        };
        assert_eq!(apply(500), Err(500))
    }
}

mod toggle_errors {
    use super::*;
    #[test]
    fn managed() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/stt",
                json!({"enabled":false}),
            )
        };
        assert_eq!(apply(409), Err(409))
    }
    #[test]
    fn load() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/stt",
                json!({"enabled":false}),
            )
        };
        assert_eq!(apply(503), Err(503))
    }
    #[test]
    fn save() {
        let t = Toolsets::builtin();
        let apply = |code| {
            put(
                &dashboard(&Unavailable(code), &t, &Env),
                "tools/toolsets/stt",
                json!({"enabled":false}),
            )
        };
        assert_eq!(apply(500), Err(500))
    }
}
