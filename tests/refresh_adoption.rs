#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/policy.rs"]
pub mod policy;
#[path = "transfer/reset.rs"]
pub mod reset;
use policy::*;

#[path = "transfer/refresh.rs"]
pub mod refresh;
use amateras_agent::gateway::session_local_migration::adopt_bot_policy;
use refresh::*;
mod legacy {
    use super::*;
    fn check(source: &str, kind: &str, case: &str, setting: &str) {
        let chat = BotChat {
            canonical: matches!(kind, "canonical" | "both"),
            follows: matches!(kind, "follower" | "both"),
            composer_pick: false,
        };
        let mut req = json!({"source":source,"request_id":"create"});
        if case == "explicit" {
            req["toolsets"] = json!(["file"])
        }
        if setting != "open" {
            req["follow_profile_config"] = json!(setting == "follows")
        }
        let cfg = json!({"gateway":{"managed_workers":case=="managed"},"agent":{"disabled_toolsets":["catalog","desktop_ui"]}});
        let mut old = json!({"source":source,"platform":surface(source),"ignore_user_config":case=="bypass","request_json":req.to_string(),"config_json":cfg.to_string(),"toolsets":["file"]});
        if case == "editor" {
            old["editor_mcp_json"] = json!("{}")
        }
        let next = adopt_bot_policy(&old, &json!({}), &Default::default(), chat).unwrap();
        let moved = chat.canonical
            && matches!(source, "cli" | "tui")
            && !matches!(case, "managed" | "bypass");
        assert_eq!(next["source"], if moved { "gui" } else { source });
        assert_eq!(
            next["platform"],
            json!(surface(if moved { "gui" } else { source }))
        );
        assert_eq!(
            next["toolsets"],
            if moved && !matches!(case, "explicit" | "editor") {
                json!(["desktop_ui", "file", "project"])
            } else {
                json!(["file"])
            }
        );
        let config: Value = serde_json::from_str(next["config_json"].as_str().unwrap()).unwrap();
        assert_eq!(
            config["follow_adopted"] == true,
            chat.follows && setting == "open" && case != "bypass"
        );
        assert_eq!(next["request_json"], old["request_json"]);
        assert_eq!(
            adopt_bot_policy(&next, &json!({}), &Default::default(), chat).unwrap(),
            next
        );
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn open() {
                check($x0, $x1, $x2, "open")
            }
            #[test]
            fn frozen() {
                check($x0, $x1, $x2, "frozen")
            }
            #[test]
            fn follows() {
                check($x0, $x1, $x2, "follows")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod normal {
                use super::*;
                axis3!($x0, $x1, "normal");
            }
            mod managed {
                use super::*;
                axis3!($x0, $x1, "managed");
            }
            mod explicit {
                use super::*;
                axis3!($x0, $x1, "explicit");
            }
            mod editor {
                use super::*;
                axis3!($x0, $x1, "editor");
            }
            mod bypass {
                use super::*;
                axis3!($x0, $x1, "bypass");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod both {
                use super::*;
                axis2!($x0, "both");
            }
            mod canonical {
                use super::*;
                axis2!($x0, "canonical");
            }
            mod follower {
                use super::*;
                axis2!($x0, "follower");
            }
            mod regular {
                use super::*;
                axis2!($x0, "regular");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod cli {
                use super::*;
                axis1!("cli");
            }
            mod tui {
                use super::*;
                axis1!("tui");
            }
            mod gui {
                use super::*;
                axis1!("gui");
            }
            mod acp {
                use super::*;
                axis1!("acp");
            }
            mod tool {
                use super::*;
                axis1!("tool");
            }
            mod oneshot {
                use super::*;
                axis1!("oneshot");
            }
        };
    }
    axis0!();
}
mod pins {
    use super::*;
    fn check(choice: &str, pin: &str, pick: &str, provider: &str) {
        let mut cfg = json!({"model":{"default":"kept"}});
        if choice == "original" {
            cfg["model"]["selection_profile"] = json!(["a", "b"])
        }
        if pin != "unset" {
            cfg["session_pins"] = json!({"reasoning":pin=="pinned"})
        }
        let old = json!({"source":"gui","platform":"desktop","request_json":"{}","config_json":cfg.to_string()});
        let mut picked = std::collections::HashSet::new();
        if matches!(pick, "both" | "model") || choice == "chosen" {
            picked.insert("model".to_owned());
        }
        if matches!(pick, "both" | "reasoning") {
            picked.insert("reasoning".to_owned());
        }
        let chat = BotChat {
            follows: true,
            canonical: false,
            composer_pick: choice == "composer",
        };
        let v = adopt_bot_policy(
            &old,
            &json!({"model":{"default":"fresh","provider":provider}}),
            &picked,
            chat,
        )
        .unwrap();
        let out: Value = serde_json::from_str(v["config_json"].as_str().unwrap()).unwrap();
        assert_eq!(out["model"]["default"], "kept");
        assert_eq!(
            out["model"]["selection_profile"],
            if choice == "original" {
                json!(["a", "b"])
            } else if chat.composer_pick || picked.contains("model") {
                json!(["fresh", if provider == "auto" { "" } else { provider }])
            } else {
                Value::Null
            }
        );
        assert_eq!(
            out["session_pins"]["reasoning"],
            if pin != "unset" {
                json!(pin == "pinned")
            } else if picked.contains("reasoning") {
                json!(true)
            } else {
                Value::Null
            }
        );
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn auto() {
                check($x0, $x1, $x2, "auto")
            }
            #[test]
            fn explicit() {
                check($x0, $x1, $x2, "explicit")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod model {
                use super::*;
                axis3!($x0, $x1, "model");
            }
            mod reasoning {
                use super::*;
                axis3!($x0, $x1, "reasoning");
            }
            mod both {
                use super::*;
                axis3!($x0, $x1, "both");
            }
            mod neither {
                use super::*;
                axis3!($x0, $x1, "neither");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod unset {
                use super::*;
                axis2!($x0, "unset");
            }
            mod cleared {
                use super::*;
                axis2!($x0, "cleared");
            }
            mod pinned {
                use super::*;
                axis2!($x0, "pinned");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod composer {
                use super::*;
                axis1!("composer");
            }
            mod chosen {
                use super::*;
                axis1!("chosen");
            }
            mod original {
                use super::*;
                axis1!("original");
            }
            mod other {
                use super::*;
                axis1!("other");
            }
        };
    }
    axis0!();
}
mod warm {
    use super::*;
    fn check(depth: usize, source: &str, guard: &str, case: &str) {
        let (db, repo, target) = ready(depth, source, false);
        let mut h = driver();
        h.bot = BotChat {
            canonical: true,
            follows: true,
            composer_pick: true,
        };
        let mut owner = Refreshes::default();
        let before = stored(&db);
        admit(
            &db,
            &target,
            if guard == "running" { "started" } else { guard },
            Some(1),
        );
        assert!(refresh_once(&repo, &mut h, &mut owner, RefreshMode::Resume).is_err());
        assert_eq!(before, stored(&db));
        db.execute("DELETE FROM session_admissions", []).unwrap();
        if case == "mcp" {
            refresh_once(&repo, &mut h, &mut owner, RefreshMode::Mcp).unwrap();
            assert_eq!(stored(&db)["source"], source);
        }
        let n = if case == "mcp" { 2 } else { 1 };
        assert_eq!(
            refresh_once(
                &repo,
                &mut h,
                &mut owner,
                if case == "full" {
                    RefreshMode::Resume
                } else {
                    RefreshMode::Adopt
                }
            )
            .unwrap(),
            Some(n)
        );
        assert_eq!(stored(&db)["platform"], "desktop");
        assert_eq!(stored(&db)["request_json"], before["request_json"]);
        assert_eq!(config(&db)["follow_adopted"], true);
        assert_eq!(config(&db)["max_turns"] == 12, case == "full");
        assert_eq!(h.replaced.unwrap().terminal, case == "full");
        assert_eq!(
            refresh_once(&repo, &mut h, &mut owner, RefreshMode::Adopt).unwrap(),
            None
        );
        assert_eq!(h.generation, n);
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn full() {
                check($x0, $x1, $x2, "full")
            }
            #[test]
            fn mcp() {
                check($x0, $x1, $x2, "mcp")
            }
            #[test]
            fn attached() {
                check($x0, $x1, $x2, "attached")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod running {
                use super::*;
                axis3!($x0, $x1, "running");
            }
            mod queued {
                use super::*;
                axis3!($x0, $x1, "queued");
            }
            mod unknown {
                use super::*;
                axis3!($x0, $x1, "unknown");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod tui {
                use super::*;
                axis2!($x0, "tui");
            }
            mod cli {
                use super::*;
                axis2!($x0, "cli");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod root {
                use super::*;
                axis1!(0);
            }
            mod child {
                use super::*;
                axis1!(1);
            }
            mod grandchild {
                use super::*;
                axis1!(2);
            }
        };
    }
    axis0!();
}
