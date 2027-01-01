use amateras_agent::{
    hermes_cli::projects_db as db,
    tools::project_tools::{handle_project, ProjectCall, WorkspaceMove},
};
use rusqlite::Connection;
use serde_json::{json, Value};
fn setup() -> (Connection, String, String) {
    let mut c = Connection::open_in_memory().unwrap();
    db::init_db(&mut c).unwrap();
    let old = db::create_project(
        &mut c,
        &json!({"name":"Old","folders":["/projects/parent"]}),
    )
    .unwrap();
    let new = db::create_project(
        &mut c,
        &json!({"name":"New Project","folders":["/projects/parent/child","/projects/second"]}),
    )
    .unwrap();
    db::set_active(&mut c, Some(&old)).unwrap();
    (c, old, new)
}

use amateras_agent::{
    approval::context::{ApprovalContext, ScopedGate},
    tools::{
        registry::ToolRegistry,
        schemas::{contracts, get_tool_definitions, BuildOptions},
    },
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
mod dispatch {
    use super::*;
    fn check(op: &str, kind: &str, source: &'static str) {
        let (c, old, id) = setup();
        let before = db::list_projects(&c, false).unwrap();
        let mut registry = ToolRegistry::default();
        let mut ctx = ApprovalContext {
            session_key: "first".into(),
            platform: if source == "gui" { "desktop" } else { "tui" }.into(),
            turn_id: "active".into(),
            ..Default::default()
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let catalog = contracts(Default::default());
        let name = "desktop_project";
        let db = Arc::new(Mutex::new(c));
        let connection = db.clone();
        catalog[name]
            .register(&mut registry, "first", move |cx, args| {
                seen.fetch_add(1, Ordering::Relaxed);
                assert_eq!(cx.session_key, "first");
                let policy = json!({"source":source,"cwd":"/projects/parent/child"});
                let call = ProjectCall {
                    task_id: Some(&cx.turn_id),
                    policy: Some(&policy),
                    overrides: None,
                };
                handle_project(
                    &mut connection.lock().unwrap(),
                    args,
                    call,
                    Some(&mut |task, path, _| {
                        assert_eq!(task, "active");
                        assert_eq!(path, "/projects/parent/child");
                        WorkspaceMove::Pending
                    }),
                )
                .to_string()
            })
            .unwrap();
        let mut options = BuildOptions::default();
        options.selection.enabled = Some(["project".to_owned()].into());
        let defs = get_tool_definitions(&mut registry, &ctx, &options, &()).unwrap();
        assert_eq!(defs.tools.len(), 1);
        let mut args = json!({"action":op,"name":if op=="switch"{"New Project"}else{"third"}});
        match kind {
            "wrong_session" => ctx.session_key = "other".into(),
            "invalid" => args["action"] = json!("delete"),
            "spoof" => args["task_id"] = json!("other"),
            "stale" => {
                registry.clear_session("first");
            }
            _ => {}
        }
        let mut gate = ScopedGate::new(
            "first",
            &json!({"tools":{"desktop_project":"allow"}}),
            |_, _, _| panic!(),
        )
        .unwrap();
        let output = registry.dispatch(
            &ctx,
            (kind != "no_gate").then_some(&mut gate),
            &defs.selection,
            name,
            &args,
        );
        let v: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(
            calls.load(Ordering::Relaxed),
            usize::from(kind == "approved"),
            "{output}"
        );
        let c = db.lock().unwrap();
        assert_eq!(db::get_active_id(&c).unwrap(), Some(old));
        if kind != "approved" {
            assert_eq!(db::list_projects(&c, false).unwrap(), before);
            return;
        }
        match op {
            "list" => assert_eq!(v["active_id"], id),
            "create" => {
                assert_eq!(v["success"], true);
                assert_eq!(db::list_projects(&c, false).unwrap().len(), 3)
            }
            _ => {
                assert_eq!(v["id"], id);
                assert_eq!(v["moved"], "pending")
            }
        }
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn gui() {
                check($x0, $x1, "gui")
            }
            #[test]
            fn tui() {
                check($x0, $x1, "tui")
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod approved {
                use super::*;
                axis2!($x0, "approved");
            }
            mod no_gate {
                use super::*;
                axis2!($x0, "no_gate");
            }
            mod wrong_session {
                use super::*;
                axis2!($x0, "wrong_session");
            }
            mod invalid {
                use super::*;
                axis2!($x0, "invalid");
            }
            mod spoof {
                use super::*;
                axis2!($x0, "spoof");
            }
            mod stale {
                use super::*;
                axis2!($x0, "stale");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod list {
                use super::*;
                axis1!("list");
            }
            mod create {
                use super::*;
                axis1!("create");
            }
            mod switch {
                use super::*;
                axis1!("switch");
            }
        };
    }
    axis0!();
}
mod platform {
    use super::*;
    fn check(source: &str, kind: &str, filter: &str) {
        use amateras_agent::gateway::session_policy::build_policy;
        let mut p = json!({"source":source});
        match kind {
            "explicit" => p["toolsets"] = json!(["file"]),
            "empty" => p["toolsets"] = json!([]),
            _ => {}
        }
        let disabled = match kind {
            "csv" => json!("web, project, catalog"),
            "disabled" => json!(["project", "catalog"]),
            _ => json!([]),
        };
        let policy = build_policy(
            &p,
            &json!({"agent":{"disabled_toolsets":disabled}}),
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            &json!({}),
            |_, _, _| {
                Ok(match kind {
                    "duplicate" => vec!["project".into(), "project".into()],
                    "empty" => vec![],
                    _ => vec!["file".into()],
                })
            },
        )
        .unwrap();
        let tools = policy["toolsets"].as_array().unwrap();
        let surface = matches!(source, "gui" | "tui");
        let included = matches!(kind, "normal" | "duplicate");
        assert_eq!(
            tools.iter().filter(|s| *s == "project").count(),
            usize::from(kind == "duplicate" || surface && included)
        );
        assert_eq!(
            tools.contains(&json!("catalog")),
            source == "gui" && included
        );
        assert_eq!(
            tools.contains(&json!("desktop_ui")),
            source == "gui" && !matches!(kind, "explicit" | "empty")
        );
        let mut registry = ToolRegistry::default();
        contracts(Default::default())["desktop_project"]
            .register(&mut registry, "session", |_, _| unreachable!())
            .unwrap();
        let mut options = BuildOptions::default();
        options.selection.enabled = Some(
            tools
                .iter()
                .map(|s| s.as_str().unwrap().to_owned())
                .collect(),
        );
        if filter == "dropped" {
            options.selection.disabled.insert("project".into());
        }
        let ctx = ApprovalContext {
            session_key: "session".into(),
            platform: policy["platform"].as_str().unwrap().into(),
            ..Default::default()
        };
        let defs = get_tool_definitions(&mut registry, &ctx, &options, &()).unwrap();
        assert_eq!(
            defs.tools.len(),
            usize::from(surface && included && filter == "enabled")
        );
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn enabled() {
                check($x0, $x1, "enabled")
            }
            #[test]
            fn dropped() {
                check($x0, $x1, "dropped")
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod normal {
                use super::*;
                axis2!($x0, "normal");
            }
            mod disabled {
                use super::*;
                axis2!($x0, "disabled");
            }
            mod csv {
                use super::*;
                axis2!($x0, "csv");
            }
            mod explicit {
                use super::*;
                axis2!($x0, "explicit");
            }
            mod empty {
                use super::*;
                axis2!($x0, "empty");
            }
            mod duplicate {
                use super::*;
                axis2!($x0, "duplicate");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod gui {
                use super::*;
                axis1!("gui");
            }
            mod tui {
                use super::*;
                axis1!("tui");
            }
            mod cli {
                use super::*;
                axis1!("cli");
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
