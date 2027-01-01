use super::fixture::*;
pub use amateras_agent::{
    gateway::{
        local_desktop_ui::ProjectTurn,
        session_setting_commands::{CommandStatus, TurnChanges},
    },
    hermes_cli::projects_db as db,
};
pub fn nonce() -> impl FnMut() -> String {
    let mut n = 0;
    move || {
        n += 1;
        format!("owner-{n}")
    }
}
pub fn cwd(folder: &str) -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(folder)
        .canonicalize()
        .unwrap()
        .to_str()
        .unwrap()
        .into()
}
pub fn projects() -> Connection {
    let mut c = Connection::open_in_memory().unwrap();
    db::init_db(&mut c).unwrap();
    c.execute("UPDATE temp.project_context SET profile='work'", [])
        .unwrap();
    for (name, folder) in [
        ("Here", "."),
        ("Gateway", "gateway"),
        ("Tests", "tests"),
        ("Missing", "removed-project-entry"),
        ("Empty", ""),
    ] {
        let folders = match folder {
            "missing" | "removed-project-entry" => {
                json!([format!("{}/removed-project-entry", cwd("."))])
            }
            "" => json!([]),
            _ => json!([cwd(folder)]),
        };
        let id = db::create_project(&mut c, &json!({"name":name,"folders":folders})).unwrap();
        if name == "Here" {
            db::set_active(&mut c, Some(&id)).unwrap()
        }
    }
    c
}
pub fn turn() -> ProjectTurn<'static> {
    ProjectTurn {
        owner_task: "turn",
        calling_task: "turn",
        overrides: None,
    }
}
pub fn switch(name: &str) -> Value {
    json!({"action":"switch","name":name})
}
