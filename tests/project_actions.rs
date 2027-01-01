use amateras_agent::{
    hermes_cli::projects_db as db,
    tools::project_tools::{handle_project, ProjectCall, WorkspaceMove},
};
use rusqlite::Connection;
use serde_json::json;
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
mod switching {
    use super::*;
    fn check(key: &str, state: &str, kind: &str) {
        let (mut c, old, id) = setup();
        if state == "archived" {
            db::archive_project(&mut c, &id).unwrap();
        }
        let row = db::lookup(&c, &id).unwrap().unwrap();
        let token = match key {
            "id" => id.clone(),
            "slug" => row["slug"].as_str().unwrap().into(),
            "upper" => row["slug"].as_str().unwrap().to_uppercase(),
            "name" => "New Project".into(),
            "padded" => "  New Project ".into(),
            _ => "NeW prOject".into(),
        };
        let task = match kind {
            "no_task" => None,
            "empty_task" => Some(""),
            _ => Some("trusted"),
        };
        let mut called = 0;
        let mut cb = |t: &str, p: &str, n: &str| {
            called += 1;
            assert_eq!(
                (t, p, n),
                ("trusted", "/projects/parent/child", "New Project")
            );
            match kind {
                "moved" => WorkspaceMove::Moved,
                "pending" => WorkspaceMove::Pending,
                "broken" => WorkspaceMove::Failed("gone".into()),
                _ => WorkspaceMove::Unowned,
            }
        };
        let v = handle_project(
            &mut c,
            &json!({"action":" switch ","name":token,"task_id":"fake","path":"/fake"}),
            ProjectCall {
                task_id: task,
                ..Default::default()
            },
            if kind == "absent" {
                None
            } else {
                Some(&mut cb)
            },
        );
        assert_eq!(v["success"], true, "{v}");
        assert_eq!(v["id"], id);
        assert_eq!(v["name"], "New Project");
        assert_eq!(v["primary_path"], "/projects/parent/child");
        assert_eq!(
            called,
            usize::from(!matches!(kind, "absent" | "no_task" | "empty_task"))
        );
        let moved = matches!(kind, "moved" | "pending");
        assert_eq!(
            v["moved"],
            if kind == "pending" {
                json!("pending")
            } else {
                json!(moved)
            }
        );
        assert_eq!(v.get("not_moved_reason").is_none(), moved);
        assert_eq!(v.get("note").is_some(), kind == "pending");
        assert_eq!(
            db::get_active_id(&c).unwrap(),
            Some(if moved { old } else { id })
        );
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn moved() {
                check($x0, $x1, "moved")
            }
            #[test]
            fn pending() {
                check($x0, $x1, "pending")
            }
            #[test]
            fn absent() {
                check($x0, $x1, "absent")
            }
            #[test]
            fn unowned() {
                check($x0, $x1, "unowned")
            }
            #[test]
            fn broken() {
                check($x0, $x1, "broken")
            }
            #[test]
            fn no_task() {
                check($x0, $x1, "no_task")
            }
            #[test]
            fn empty_task() {
                check($x0, $x1, "empty_task")
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod live {
                use super::*;
                axis2!($x0, "live");
            }
            mod archived {
                use super::*;
                axis2!($x0, "archived");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod id {
                use super::*;
                axis1!("id");
            }
            mod slug {
                use super::*;
                axis1!("slug");
            }
            mod name {
                use super::*;
                axis1!("name");
            }
            mod upper {
                use super::*;
                axis1!("upper");
            }
            mod padded {
                use super::*;
                axis1!("padded");
            }
            mod mixed {
                use super::*;
                axis1!("mixed");
            }
        };
    }
    axis0!();
}
mod visibility {
    use super::*;
    fn check(source: &str, scope: &str, kind: &str, task: &str) {
        let (mut c, old, id) = setup();
        let path = match kind {
            "direct" => "/projects/parent/child",
            "nested" => "/projects/parent/child/sub",
            "secondary" => "/projects/second/README",
            "outside" => "/projects/parent/children",
            _ => "",
        };
        let policy = json!({"source":source,"cwd":if scope=="frozen"{path}else{"/other"}});
        let overrides = match scope {
            "session" => json!({"cwd_source":"session","cwd":path,"host_workspace":"wrong"}),
            "host" => json!({"cwd_source":"default","cwd":"wrong","host_workspace":path}),
            "missing" => json!({"cwd_source":null}),
            _ => json!({}),
        };
        let v = handle_project(
            &mut c,
            &json!({"action":"list"}),
            ProjectCall {
                task_id: (task == "bound").then_some("turn"),
                policy: Some(&policy),
                overrides: Some(&overrides),
            },
            None,
        );
        let expected =
            if task == "anonymous" || scope == "frozen" && !matches!(source, "gui" | "tui") {
                Some(&old)
            } else if scope == "missing" || kind == "blank" {
                None
            } else if kind == "outside" {
                Some(&old)
            } else {
                Some(&id)
            };
        assert_eq!(v["active_id"], json!(expected), "{v}");
        let list = v["projects"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        for row in list {
            assert_eq!(row["active"], row["id"] == v["active_id"]);
            assert_eq!(row.as_object().unwrap().len(), 5)
        }
        assert_eq!(db::get_active_id(&c).unwrap(), Some(old));
    }
    macro_rules! axis3 {
        ($x0:expr,$x1:expr,$x2:expr) => {
            #[test]
            fn bound() {
                check($x0, $x1, $x2, "bound")
            }
            #[test]
            fn anonymous() {
                check($x0, $x1, $x2, "anonymous")
            }
        };
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            mod direct {
                use super::*;
                axis3!($x0, $x1, "direct");
            }
            mod nested {
                use super::*;
                axis3!($x0, $x1, "nested");
            }
            mod secondary {
                use super::*;
                axis3!($x0, $x1, "secondary");
            }
            mod outside {
                use super::*;
                axis3!($x0, $x1, "outside");
            }
            mod blank {
                use super::*;
                axis3!($x0, $x1, "blank");
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod frozen {
                use super::*;
                axis2!($x0, "frozen");
            }
            mod session {
                use super::*;
                axis2!($x0, "session");
            }
            mod host {
                use super::*;
                axis2!($x0, "host");
            }
            mod missing {
                use super::*;
                axis2!($x0, "missing");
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
            mod messaging {
                use super::*;
                axis1!("messaging");
            }
        };
    }
    axis0!();
}
mod creation {
    use super::*;
    fn check(label: &str, kind: &str, after: &str) {
        let (mut c, old, id) = setup();
        let name = match label {
            "plain" => "project",
            "trimmed" => "  another project  ",
            _ => "案件🗂",
        };
        let mut args = json!({"action":"create","name":name});
        if kind != "without" {
            args["path"] = json!(match kind {
                "primary" => "/projects/parent/child",
                "secondary" => "/projects/second",
                "normalized" => " /projects/test/../parent/child ",
                "new_folder" => "/projects/new",
                _ => "  ",
            });
        }
        let v = handle_project(
            &mut c,
            &args,
            ProjectCall::default(),
            Some(&mut |_, _, _| unreachable!()),
        );
        assert_eq!(v["success"], true, "{v}");
        assert_eq!(db::get_active_id(&c).unwrap(), Some(old));
        let reused = matches!(kind, "primary" | "normalized");
        assert_eq!(v["id"] == id, reused);
        assert_eq!(v["name"], if reused { "New Project" } else { name.trim() });
        let count = if reused { 2 } else { 3 };
        assert_eq!(db::list_projects(&c, false).unwrap().len(), count);
        match after {
            "list" => {
                let list = handle_project(
                    &mut c,
                    &json!({"action":"list"}),
                    ProjectCall::default(),
                    None,
                );
                assert_eq!(list["projects"].as_array().unwrap().len(), count);
            }
            "repeat" => {
                let again = handle_project(&mut c, &args, ProjectCall::default(), None);
                assert_eq!(v["id"] == again["id"], !matches!(kind, "empty" | "without"))
            }
            _ => {
                let sw = handle_project(
                    &mut c,
                    &json!({"action":"switch","name":v["id"]}),
                    ProjectCall::default(),
                    None,
                );
                assert_eq!(sw["moved"], false);
                assert_eq!(
                    sw["not_moved_reason"],
                    if matches!(kind, "empty" | "without") {
                        "project has no folder"
                    } else {
                        "no calling session"
                    }
                );
            }
        }
    }
    macro_rules! axis2 {
        ($x0:expr,$x1:expr) => {
            #[test]
            fn list() {
                check($x0, $x1, "list")
            }
            #[test]
            fn repeat() {
                check($x0, $x1, "repeat")
            }
            #[test]
            fn switch_project() {
                check($x0, $x1, "switch_project")
            }
        };
    }
    macro_rules! axis1 {
        ($x0:expr) => {
            mod without {
                use super::*;
                axis2!($x0, "without");
            }
            mod empty {
                use super::*;
                axis2!($x0, "empty");
            }
            mod primary {
                use super::*;
                axis2!($x0, "primary");
            }
            mod secondary {
                use super::*;
                axis2!($x0, "secondary");
            }
            mod normalized {
                use super::*;
                axis2!($x0, "normalized");
            }
            mod new_folder {
                use super::*;
                axis2!($x0, "new_folder");
            }
        };
    }
    macro_rules! axis0 {
        () => {
            mod plain {
                use super::*;
                axis1!("plain");
            }
            mod trimmed {
                use super::*;
                axis1!("trimmed");
            }
            mod unicode {
                use super::*;
                axis1!("unicode");
            }
        };
    }
    axis0!();
}
