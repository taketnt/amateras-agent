use amateras_agent::{
    gateway::session_policy_refresh::{refresh_request, refreshed_policy},
    tools::toolsets::enabled_mcp_server_names,
};
use serde_json::{json, Value};
use std::collections::HashSet;
fn base(cfg: Value, request: Value) -> Value {
    json!({"source":"gui","platform":"desktop","cwd":env!("CARGO_MANIFEST_DIR"),"model":"chosen","toolsets":["file","old"],"config_json":cfg.to_string(),"terminal_json":"{}","request_json":request.to_string()})
}
fn decode(p: &Value, key: &str) -> Value {
    serde_json::from_str(p[key].as_str().unwrap()).unwrap()
}
mod settings {
    use super::*;
    fn check(backend: &str, folder: &str, level: &str, mode: &str) {
        let mut request = json!({});
        let mut picked = HashSet::new();
        if folder == "explicit" {
            request["cwd_explicit"] = json!(true)
        }
        if folder == "picked" {
            picked.insert("workspace".to_string());
        }
        let mut cfg = json!({"max_turns":2,"model":{"default":"chosen","provider":"saved"},"agent":{"reasoning_effort":"low","max_turns":3,"reasoning_overrides":{"old":"low"}}});
        if level == "launch" {
            request["reasoning"] = json!("low")
        }
        if matches!(level, "command" | "unpin") {
            picked.insert("reasoning".to_string());
        }
        if matches!(level, "pin" | "unpin") {
            cfg["session_pins"] = json!({"reasoning":level=="pin"})
        }
        if mode == "fixed" {
            request["max_turns"] = json!(2);
            request["toolsets"] = json!(["file"])
        }
        if mode == "checkpoints" {
            request["checkpoints"] = json!(true)
        }
        let old = base(cfg, request);
        let live = json!({"max_turns":8,"agent":{"max_turns":9,"reasoning_effort":"max","disabled_toolsets":["web"]},"model":{"default":"other"},"checkpoints":{"enabled":false,"keep":3}});
        let term = json!({"TERMINAL_ENV":if backend=="mounted"{"docker"}else{backend},"TERMINAL_DOCKER_MOUNT_CWD_TO_WORKSPACE":if backend=="mounted"{" YES "}else{"off"},"TERMINAL_CWD":"/guest","secret":"hidden"});
        let tools = ["web".to_string()].into();
        let v = refreshed_policy(
            &old,
            &live,
            &term,
            &picked,
            mode == "mcp",
            &tools,
            &Default::default(),
        )
        .unwrap();
        if mode == "mcp" {
            assert_eq!(v, old);
            return;
        }
        let next = decode(&v, "config_json");
        assert_eq!(next["model"]["default"], "chosen");
        assert_eq!(next["max_turns"], if mode == "fixed" { 2 } else { 8 });
        assert_eq!(
            next["agent"]["max_turns"],
            if mode == "fixed" { 3 } else { 9 }
        );
        let follows = matches!(level, "default_level" | "unpin");
        assert_eq!(
            next["agent"]["reasoning_effort"],
            if follows { "max" } else { "low" }
        );
        assert_eq!(next["agent"]["reasoning_overrides"].is_null(), follows);
        assert_eq!(
            next["checkpoints"],
            json!({"enabled":mode=="checkpoints","keep":3})
        );
        assert_eq!(
            v["toolsets"],
            if mode == "fixed" {
                json!(["file", "old"])
            } else {
                json!(["web"])
            }
        );
        let terminal = decode(&v, "terminal_json");
        assert!(terminal.get("secret").is_none());
        assert_eq!(
            terminal["TERMINAL_CWD"],
            if folder != "default_folder" || matches!(backend, "local" | "mounted") {
                env!("CARGO_MANIFEST_DIR")
            } else {
                "/guest"
            }
        );
        let again = refreshed_policy(
            &v,
            &live,
            &term,
            &picked,
            false,
            &tools,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(again, v);
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn open() {
                check($x0, $x1, $x2, "open")
            }
            #[test]
            fn fixed() {
                check($x0, $x1, $x2, "fixed")
            }
            #[test]
            fn checkpoints() {
                check($x0, $x1, $x2, "checkpoints")
            }
            #[test]
            fn mcp() {
                check($x0, $x1, $x2, "mcp")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod default_level {
                use super::*;
                axis3!($x0, $x1, "default_level");
            }
            mod command {
                use super::*;
                axis3!($x0, $x1, "command");
            }
            mod launch {
                use super::*;
                axis3!($x0, $x1, "launch");
            }
            mod pin {
                use super::*;
                axis3!($x0, $x1, "pin");
            }
            mod unpin {
                use super::*;
                axis3!($x0, $x1, "unpin");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod default_folder {
                use super::*;
                axis2!($x0, "default_folder");
            }
            mod explicit {
                use super::*;
                axis2!($x0, "explicit");
            }
            mod picked {
                use super::*;
                axis2!($x0, "picked");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod local {
                use super::*;
                axis1!("local");
            }
            mod docker {
                use super::*;
                axis1!("docker");
            }
            mod mounted {
                use super::*;
                axis1!("mounted");
            }
            mod remote {
                use super::*;
                axis1!("remote");
            }
        };
    }
    axis0!();
}
mod servers {
    use super::*;
    fn check(choice: &str, state: &str, mode: &str, spelling: &str) {
        let server = if choice == "literal" {
            "mcp-old"
        } else {
            "old"
        };
        let req = match choice {
            "automatic" => json!({}),
            "excluded" => json!({"toolsets":["no_mcp"]}),
            "alias" | "literal" => json!({"toolsets":["file","mcp-old"]}),
            _ => json!({"toolsets":["file","old"]}),
        };
        let mut old = base(
            json!({"mcp_servers":{(server):{"url":"saved"}}}),
            req.clone(),
        );
        old["toolsets"] = json!(["file", server]);
        if mode == "editor" {
            old["editor_mcp_json"] = json!("{}")
        }
        if mode == "bypass" {
            old["ignore_user_config"] = json!(true)
        }
        let mut live = json!({"mcp_servers":{"new":{"url":"local","headers":{"key":"private"}}}});
        if state != "removed" {
            live["mcp_servers"][server] = json!({"enabled":state!="disabled","disabled":state=="disabled_flag","url":"changed","env":{"api_key":"private"}})
        }
        let enabled = enabled_mcp_server_names(&live);
        let selected = [
            "file".to_owned(),
            "new".into(),
            if spelling == "direct" {
                server.into()
            } else {
                format!("mcp-{server}")
            },
        ]
        .into();
        let request = refresh_request(&old, &live).unwrap();
        if matches!(choice, "allow" | "alias" | "literal") && state != "enabled" {
            assert_eq!(request["toolsets"], json!(["file"]))
        } else {
            assert_eq!(request, req)
        }
        let v = refreshed_policy(
            &old,
            &live,
            &json!({}),
            &HashSet::new(),
            mode == "mcp",
            &selected,
            &enabled,
        )
        .unwrap();
        assert!(!v.to_string().contains("private"));
        let cfg = decode(&v, "config_json");
        if matches!(mode, "editor" | "bypass") {
            assert_eq!(cfg["mcp_servers"][server]["url"], "saved");
            assert_eq!(v["toolsets"], old["toolsets"]);
            return;
        }
        assert_eq!(
            v["toolsets"].as_array().unwrap().contains(&json!("new")),
            choice == "automatic"
        );
        assert_eq!(
            v["toolsets"].as_array().unwrap().contains(&json!(server)),
            choice != "excluded" && state == "enabled"
        );
        if state == "removed" && !matches!(choice, "excluded" | "automatic") {
            assert_eq!(cfg["mcp_servers"][server], json!({"enabled":false}))
        }
        assert_eq!(v["request_json"], old["request_json"]);
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn direct() {
                check($x0, $x1, $x2, "direct")
            }
            #[test]
            fn prefixed() {
                check($x0, $x1, $x2, "prefixed")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod full {
                use super::*;
                axis3!($x0, $x1, "full");
            }
            mod mcp {
                use super::*;
                axis3!($x0, $x1, "mcp");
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
            mod enabled {
                use super::*;
                axis2!($x0, "enabled");
            }
            mod removed {
                use super::*;
                axis2!($x0, "removed");
            }
            mod disabled {
                use super::*;
                axis2!($x0, "disabled");
            }
            mod disabled_flag {
                use super::*;
                axis2!($x0, "disabled_flag");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod allow {
                use super::*;
                axis1!("allow");
            }
            mod alias {
                use super::*;
                axis1!("alias");
            }
            mod excluded {
                use super::*;
                axis1!("excluded");
            }
            mod automatic {
                use super::*;
                axis1!("automatic");
            }
            mod literal {
                use super::*;
                axis1!("literal");
            }
        };
    }
    axis0!();
}
