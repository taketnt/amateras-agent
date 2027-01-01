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

use amateras_agent::{
    agent::terminal_env_provider::{Check, Status},
    hermes_cli::{
        browser_connect::BrowserSnapshot,
        web_routers::tools::{RuntimeHost, TerminalCatalog, ToolAction, ToolRuntime},
    },
    tools::computer_use::permissions::ComputerSnapshot,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};
#[derive(Default)]
struct Desktop {
    vars: RefCell<BTreeMap<String, String>>,
    locked: Cell<Option<&'static str>>,
    saves: Cell<usize>,
    actions: RefCell<Vec<ToolAction>>,
    failure: Cell<bool>,
    plugin: Cell<bool>,
    alternate: Cell<bool>,
    probes: Cell<usize>,
    ssh: Cell<bool>,
}
impl ToolEnvironment for Desktop {
    fn present(&self, key: &str) -> bool {
        self.vars.borrow().contains_key(key)
    }
}
impl RuntimeHost for Desktop {
    fn allow_key(&self, k: &str) -> Result<(), u16> {
        if self.locked.get() == Some(k) {
            Err(409)
        } else {
            Ok(())
        }
    }
    fn commit_env(&self, updates: &BTreeMap<String, String>) -> Result<(), u16> {
        if self.failure.get() {
            return Err(503);
        }
        self.saves.set(self.saves.get() + 1);
        self.vars.borrow_mut().extend(updates.clone());
        Ok(())
    }
    fn start(&self, a: ToolAction) -> Result<Value, u16> {
        if self.failure.get() {
            return Err(409);
        }
        self.actions.borrow_mut().push(a);
        Ok(json!({"action":a.action_id()}))
    }
    fn browsers(&self) -> Result<BrowserSnapshot, u16> {
        if self.failure.get() {
            Err(503)
        } else {
            Ok(Default::default())
        }
    }
    fn computer(&self) -> Result<ComputerSnapshot, u16> {
        if self.failure.get() {
            Err(503)
        } else {
            Ok(ComputerSnapshot {
                alternate: self.alternate.get(),
                ..Default::default()
            })
        }
    }
    fn terminals(&self) -> TerminalCatalog {
        let mut c = TerminalCatalog::default();
        if self.plugin.get() {
            for (id, label) in [
                ("sandbox", "Sandbox"),
                ("local", "Shadow"),
                ("../bad", "Bad"),
                ("unsafe", "bad\nlabel"),
            ] {
                c.plugins.insert(id.into(), (label.into(), "Remote".into()));
            }
        }
        c
    }
    fn ssh_defaults(&self) -> (String, String) {
        if self.ssh.get() {
            ("fallback".into(), "test".into())
        } else {
            Default::default()
        }
    }
    fn probe(&self, id: &str) -> Option<Check> {
        self.probes.set(self.probes.get() + 1);
        let status = match id {
            "sandbox" => Status::Ready,
            "docker" => Status::NeedsSetup,
            _ => return None,
        };
        Some(Check {
            status,
            label: id.into(),
            detail: if self.failure.get() {
                "bad\nprobe"
            } else {
                "test probe"
            }
            .into(),
        })
    }
}
fn runtime<'a>(s: &'a dyn ProfileSettings, t: &'a Toolsets, d: &'a Desktop) -> ToolRuntime<'a> {
    ToolRuntime {
        tools: dashboard(s, t, d),
        hosts: [("home".into(), d as &dyn RuntimeHost)].into(),
        allow_actions: true,
    }
}
fn row(v: &Value, id: &str) -> Value {
    v["backends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == id)
        .cloned()
        .unwrap_or_default()
}
const ENV: &str = "tools/toolsets/web/env";
const LIST: &str = "tools/terminal/backends";
const SELECT: &str = "tools/terminal/backend";
const COMPUTER: &str = "tools/computer-use/status";
const GRANT: &str = "tools/computer-use/permissions/grant";
const BROWSER: &str = "tools/browser/real-profile";
fn post(h: &ToolRuntime<'_>, group: &str, key: &str) -> Result<Value, u16> {
    request(
        h,
        "POST",
        &format!("tools/toolsets/{group}/post-setup"),
        None,
        json!({"key":key}),
    )
}

mod environment {
    use super::*;
    #[test]
    fn atomic() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = put(
            &h,
            ENV,
            json!({"env":{"CUSTOM":" color ","EXA_API_KEY":" sample "}}),
        )
        .unwrap();
        assert_eq!(d.saves.get(), 1);
        assert_eq!(d.vars.borrow()["CUSTOM"], "color");
        assert_eq!(d.vars.borrow()["EXA_API_KEY"], "sample");
        assert_eq!(v["is_set"], json!({"CUSTOM":true,"EXA_API_KEY":true}));
        assert!(!v.to_string().contains("sample"))
    }
    #[test]
    fn skipped() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = put(&h, ENV, json!({"env":{"CUSTOM":" ","EXA_API_KEY":"value"}})).unwrap();
        assert_eq!(v["saved"], json!(["EXA_API_KEY"]));
        assert_eq!(v["skipped"], json!(["CUSTOM"]))
    }
    #[test]
    fn empty() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = put(&h, ENV, json!({"env":{}})).unwrap();
        assert_eq!(v["is_set"], json!({"CUSTOM":false,"EXA_API_KEY":false}));
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn unchanged() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.vars.borrow_mut().insert("CUSTOM".into(), "old".into());
        d.locked.set(Some("CUSTOM"));
        let v = put(&h, ENV, json!({"env":{"CUSTOM":"  "}})).unwrap();
        assert_eq!(v["is_set"]["CUSTOM"], true);
        assert_eq!(d.vars.borrow()["CUSTOM"], "old");
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn locked() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.locked.set(Some("EXA_API_KEY"));
        assert_eq!(
            put(&h, ENV, json!({"env":{"CUSTOM":"one","EXA_API_KEY":"two"}})),
            Err(409)
        );
        assert!(d.vars.borrow().is_empty());
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn failure() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.failure.set(true);
        assert_eq!(put(&h, ENV, json!({"env":{"CUSTOM":"test"}})), Err(503));
        assert!(d.vars.borrow().is_empty())
    }
    #[test]
    fn missing() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, "tools/toolsets/other/env", json!({"env":{}})),
            Err(400)
        )
    }
    #[test]
    fn scope() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            request(
                &h,
                "PUT",
                ENV,
                Some("home"),
                json!({"profile":"other","env":{"CUSTOM":"color"}})
            ),
            Err(403)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn readback() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        put(
            &h,
            ENV,
            json!({"env":{"EXA_API_KEY":"sample","CUSTOM":"color"}}),
        )
        .unwrap();
        let v = get(&h, "tools/toolsets/web/config").unwrap();
        assert_eq!(v["providers"][0]["status"], "ready");
        assert!(!v.to_string().contains("sample"))
    }
    #[test]
    fn readonly() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.tools.writable = false;
        assert_eq!(put(&h, ENV, json!({"env":{"CUSTOM":"value"}})), Err(403))
    }
    #[test]
    fn alternative() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"CUSTOM":"sample","ALT":"x"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn alias() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"CUSTOM":"sample","ALIAS":"x"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn managed() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"CUSTOM":"sample","HIDDEN":"x"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn system() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"CUSTOM":"sample","PATH":"x"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn case() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"CUSTOM":"sample","custom":"x"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn space() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(
                &h,
                ENV,
                json!({"env":{"CUSTOM":"sample","EXA_API_KEY ":"x"}})
            ),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn mask() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(put(&h, ENV, json!({"env":{"EXA_API_KEY":"***"}})), Err(400));
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn preview() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"EXA_API_KEY":"abcd...efgh"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn redacted() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"EXA_API_KEY":"«redacted»"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn multiline() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"EXA_API_KEY":"test\nother"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn invalid() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(put(&h, ENV, json!({"env":{"EXA_API_KEY":"\0x"}})), Err(400));
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn unicode() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            put(&h, ENV, json!({"env":{"EXA_API_KEY":"日本語"}})),
            Err(400)
        );
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn number() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(put(&h, ENV, json!({"env":{"EXA_API_KEY":7}})), Err(422));
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn boolean() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(put(&h, ENV, json!({"env":{"EXA_API_KEY":false}})), Err(422));
        assert_eq!(d.saves.get(), 0)
    }
    #[test]
    fn array() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(put(&h, ENV, json!({"env":{"EXA_API_KEY":[]}})), Err(422));
        assert_eq!(d.saves.get(), 0)
    }
}

mod actions {
    use super::*;
    #[test]
    fn chromium() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = post(&h, "browser", "chromium").unwrap();
        assert_eq!(v, json!({"action":"tools-post-setup","key":"chromium"}));
        assert_eq!(d.actions.borrow()[0], ToolAction::Chromium);
        let action = d.actions.borrow()[0];
        assert_eq!(action.arguments(), ["tools", "post-setup", "chromium"])
    }
    #[test]
    fn cua_driver() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = post(&h, "computer_use", "cua_driver").unwrap();
        assert_eq!(v, json!({"action":"tools-post-setup","key":"cua_driver"}));
        assert_eq!(d.actions.borrow()[0], ToolAction::ComputerDriver);
        let action = d.actions.borrow()[0];
        assert_eq!(action.arguments(), ["tools", "post-setup", "cua_driver"])
    }
    #[test]
    fn openai_codex() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = post(&h, "image_gen", "openai_codex").unwrap();
        assert_eq!(v, json!({"action":"tools-post-setup","key":"openai_codex"}));
        assert_eq!(d.actions.borrow()[0], ToolAction::CodexLogin);
        let action = d.actions.borrow()[0];
        assert_eq!(action.arguments(), ["tools", "post-setup", "openai_codex"])
    }
    #[test]
    fn wrong() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(post(&h, "browser", "cua_driver"), Err(400));
        assert!(d.actions.borrow().is_empty())
    }
    #[test]
    fn hidden() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(post(&h, "web", "openai_codex"), Err(400))
    }
    #[test]
    fn unknown() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(post(&h, "unknown", "chromium"), Err(400))
    }
    #[test]
    fn arbitrary() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(post(&h, "browser", "chromium --flag"), Err(400))
    }
    #[test]
    fn busy() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.failure.set(true);
        assert_eq!(post(&h, "browser", "chromium"), Err(409))
    }
    #[test]
    fn denied() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.allow_actions = false;
        assert_eq!(post(&h, "browser", "chromium"), Err(403))
    }
    #[test]
    fn readonly() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.tools.writable = false;
        assert_eq!(post(&h, "browser", "chromium"), Err(403))
    }
    #[test]
    fn no_implicit() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        put(&h, "tools/toolsets/browser", json!({"enabled":true})).unwrap();
        assert!(d.actions.borrow().is_empty())
    }
    #[test]
    fn linux() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(request(&h, "POST", GRANT, None, Value::Null), Err(400));
        assert!(d.actions.borrow().is_empty())
    }
    #[test]
    fn mac() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.tools.profiles.get_mut("home").unwrap().os = "darwin";
        assert_eq!(
            request(&h, "POST", GRANT, None, Value::Null).unwrap()["action"],
            "computer-use-grant"
        );
        let action = d.actions.borrow()[0];
        assert_eq!(action.arguments(), ["computer-use", "permissions", "grant"])
    }
    #[test]
    fn alternate() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.tools.profiles.get_mut("home").unwrap().os = "darwin";
        d.alternate.set(true);
        assert_eq!(request(&h, "POST", GRANT, None, Value::Null), Err(400))
    }
    #[test]
    fn disabled() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.allow_actions = false;
        assert_eq!(request(&h, "POST", GRANT, None, Value::Null), Err(403))
    }
}

mod terminal {
    use super::*;
    #[test]
    fn default_backend() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = get(&h, LIST).unwrap();
        assert_eq!(v["active"], "local");
        assert_eq!(row(&v, "local")["status"], "ready");
        assert_eq!(v["backends"].as_array().unwrap().len(), 5)
    }
    #[test]
    fn active() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        put(&h, SELECT, json!({"backend":" SSH "})).unwrap();
        let v = get(&h, LIST).unwrap();
        assert_eq!(v["active"], "ssh");
        assert_eq!(row(&v, "ssh")["active"], true);
        assert_eq!(row(&v, "local")["active"], false)
    }
    #[test]
    fn unavailable() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let v = get(&h, LIST).unwrap();
        assert_eq!(row(&v, "ssh")["status"], "needs_setup");
        assert_eq!(
            row(&v, "ssh")["detail"],
            "Set terminal.ssh_host and terminal.ssh_user."
        )
    }
    #[test]
    fn ssh() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.ssh.set(true);
        assert_eq!(
            row(&get(&h, LIST).unwrap(), "ssh")["detail"],
            "test@fallback"
        )
    }
    #[test]
    fn precedence() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        s.save(|v| v["terminal"] = json!({"ssh_user":" custom "}))
            .unwrap();
        d.ssh.set(true);
        assert_eq!(
            row(&get(&h, LIST).unwrap(), "ssh")["detail"],
            "custom@fallback"
        )
    }
    #[test]
    fn missing_user() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        s.save(|v| v["terminal"] = json!({"ssh_host":"example"}))
            .unwrap();
        assert_eq!(
            row(&get(&h, LIST).unwrap(), "ssh")["detail"],
            "Set terminal.ssh_user."
        )
    }
    #[test]
    fn missing_host() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        s.save(|v| v["terminal"] = json!({"ssh_user":"example"}))
            .unwrap();
        assert_eq!(
            row(&get(&h, LIST).unwrap(), "ssh")["detail"],
            "Set terminal.ssh_host."
        )
    }
    #[test]
    fn docker() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let r = row(&get(&h, LIST).unwrap(), "docker");
        assert_eq!(r["status"], "needs_setup");
        assert_eq!(r["detail"], "test probe")
    }
    #[test]
    fn broken_probe() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.failure.set(true);
        let v = get(&h, LIST).unwrap();
        assert_eq!(row(&v, "docker")["status"], "unavailable");
        assert_eq!(row(&v, "local")["status"], "ready");
        assert!(!v.to_string().contains("bad"))
    }
    #[test]
    fn modal() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut vars = d.vars.borrow_mut();
        vars.insert("MODAL_TOKEN_ID".into(), "id".into());
        vars.insert("MODAL_TOKEN_SECRET".into(), "private_value".into());
        drop(vars);
        let v = get(&h, LIST).unwrap();
        assert_eq!(row(&v, "modal")["status"], "ready");
        assert!(!v.to_string().contains("private_value"))
    }
    #[test]
    fn partial() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.vars
            .borrow_mut()
            .insert("MODAL_TOKEN_ID".into(), "id".into());
        assert_eq!(
            row(&get(&h, LIST).unwrap(), "modal")["status"],
            "needs_setup"
        )
    }
    #[test]
    fn daytona() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.vars
            .borrow_mut()
            .insert("DAYTONA_API_KEY".into(), "example".into());
        assert_eq!(row(&get(&h, LIST).unwrap(), "daytona")["status"], "ready")
    }
    #[test]
    fn missing_key() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            row(&get(&h, LIST).unwrap(), "daytona")["status"],
            "needs_setup"
        )
    }
    #[test]
    fn plugin() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.plugin.set(true);
        assert_eq!(row(&get(&h, LIST).unwrap(), "sandbox")["status"], "ready");
        assert_eq!(
            put(&h, SELECT, json!({"backend":"sandbox"})).unwrap()["backend"],
            "sandbox"
        )
    }
    #[test]
    fn shadow() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.plugin.set(true);
        let v = get(&h, LIST).unwrap();
        assert_eq!(row(&v, "local")["label"], "Local");
        assert_eq!(v["backends"].as_array().unwrap().len(), 6)
    }
    #[test]
    fn invalid() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.plugin.set(true);
        for id in ["../bad", "unsafe", "", "unregistered"] {
            assert_eq!(put(&h, SELECT, json!({"backend":id})), Err(400))
        }
    }
    #[test]
    fn removed() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.plugin.set(true);
        put(&h, SELECT, json!({"backend":"sandbox"})).unwrap();
        d.plugin.set(false);
        assert_eq!(get(&h, LIST).unwrap()["active"], "local");
        assert_eq!(s.load().unwrap()["terminal"]["backend"], "sandbox")
    }
    #[test]
    fn no_probe() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        put(&h, SELECT, json!({"backend":"docker"})).unwrap();
        assert_eq!(d.probes.get(), 0)
    }
    #[test]
    fn preserve() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        s.save(|v| v["terminal"] = json!({"ssh_host":"test"}))
            .unwrap();
        put(&h, SELECT, json!({"backend":"docker"})).unwrap();
        assert_eq!(s.load().unwrap()["terminal"]["ssh_host"], "test")
    }
    #[test]
    fn malformed() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        s.save(|v| v["terminal"] = json!([])).unwrap();
        assert_eq!(put(&h, SELECT, json!({"backend":"local"})), Err(409))
    }
    #[test]
    fn denied() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.tools.writable = false;
        assert_eq!(put(&h, SELECT, json!({"backend":"ssh"})), Err(403))
    }
    #[test]
    fn cross() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(
            request(
                &h,
                "PUT",
                SELECT,
                Some("home"),
                json!({"profile":"else","backend":"local"})
            ),
            Err(403)
        )
    }
}

mod desktop {
    use super::*;
    #[test]
    fn browser() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(get(&h, BROWSER).unwrap()["platform"], "Linux")
    }
    #[test]
    fn computer() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(get(&h, COMPUTER).unwrap()["installed"], false);
        assert!(d.actions.borrow().is_empty())
    }
    #[test]
    fn no_browser() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.failure.set(true);
        assert_eq!(get(&h, BROWSER), Err(503))
    }
    #[test]
    fn no_driver() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        d.failure.set(true);
        assert_eq!(get(&h, COMPUTER), Err(503))
    }
    #[test]
    fn scope() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        for id in [BROWSER, COMPUTER, LIST] {
            assert_eq!(
                request(&h, "GET", id, Some("unknown"), Value::Null),
                Err(404)
            )
        }
    }
    #[test]
    fn missing() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        let mut h = h;
        h.hosts.clear();
        assert_eq!(get(&h, BROWSER), Err(503));
        assert!(get(&h, "tools/toolsets").is_ok())
    }
    #[test]
    fn profile() {
        let t = Toolsets::builtin();
        let s = SaveGate::new(json!({}));
        let d = Desktop::default();
        let h = runtime(&s, &t, &d);
        assert_eq!(get(&h, "tools/browser/real-profile?profile=all"), Err(403))
    }
}

mod store {
    use super::*;
    #[test]
    fn managed() {
        let t = Toolsets::builtin();
        let d = Desktop::default();
        assert_eq!(
            put(
                &runtime(&Unavailable(409), &t, &d),
                SELECT,
                json!({"backend":"ssh"})
            ),
            Err(409)
        )
    }
    #[test]
    fn failed() {
        let t = Toolsets::builtin();
        let d = Desktop::default();
        assert_eq!(
            put(
                &runtime(&Unavailable(500), &t, &d),
                SELECT,
                json!({"backend":"ssh"})
            ),
            Err(500)
        )
    }
    #[test]
    fn offline() {
        let t = Toolsets::builtin();
        let d = Desktop::default();
        assert_eq!(get(&runtime(&Unavailable(503), &t, &d), LIST), Err(503))
    }
}
