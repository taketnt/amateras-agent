#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/tool_edits.rs"]
pub mod edits;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/session_tools.rs"]
pub mod support;
use edits::*;
use fixture::{json, Value};
fn groups() -> Toolsets {
    Toolsets::for_session(&support::registry(), "route")
}

#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    hermes_cli::config_backend::read_config_doc,
    tui_gateway::{
        methods_config::ProfilePreferences,
        methods_tools::{ToolChangeOwner, ToolSettings, WithToolSettings},
    },
};
use client::{
    actor, link, rpc, AuthorityConnection, AuthorityRefusal, ControlResult, Handler, Host,
};
use fixture::root;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};
use temp::Temp;
const METHOD: &str = "tools.configure";
struct Guard<'a> {
    revoked: &'a Cell<bool>,
}
impl Handler for Guard<'_> {
    fn owns(&self, _: &AuthorityConnection, s: &str) -> bool {
        s == root()
    }
    fn owner(&self, a: &AuthorityConnection, s: &str) -> ControlResult<()> {
        if !self.owns(a, s) || self.revoked.get() {
            return Err(AuthorityRefusal::new("permission_denied"));
        }
        Ok(())
    }
    fn accepts(&self, _: &AuthorityConnection, _: &str) -> bool {
        true
    }
    fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
        assert_eq!(m, "session.resume", "must never reach legacy settings");
        Host::default().call(a, m, p)
    }
}
struct Lease<'a> {
    home: &'a Path,
    mode: &'a str,
    revoked: &'a Cell<bool>,
    checked: Cell<usize>,
    approved: usize,
    commits: Vec<Option<String>>,
    paths: Vec<String>,
}
impl<'a> Lease<'a> {
    fn new(home: &'a Path, mode: &'a str, revoked: &'a Cell<bool>) -> Self {
        Self {
            home,
            mode,
            revoked,
            checked: Cell::new(0),
            approved: 0,
            commits: vec![],
            paths: vec![],
        }
    }
    fn file(&self) -> PathBuf {
        self.home.join("config.yaml")
    }
}
impl ToolChangeOwner for Lease<'_> {
    fn idle_generation(&self, a: &AuthorityConnection, s: Option<&str>) -> ControlResult<u64> {
        assert_eq!(a.profile(), "work");
        assert_eq!(a.subject(), "owner");
        if let Some(s) = s {
            assert_eq!(s, root())
        }
        self.checked.set(self.checked.get() + 1);
        match self.mode {
            "busy" => Err(AuthorityRefusal::new("session_busy")),
            "busy_later" if self.approved != 0 => Err(AuthorityRefusal::new("session_busy")),
            "stale" if self.approved != 0 => Ok(6),
            "forbid" => Err(AuthorityRefusal::new("permission_denied")),
            _ => Ok(5),
        }
    }
    fn approve(
        &mut self,
        _: &AuthorityConnection,
        _: Option<&str>,
        edit: &ToolEdit,
    ) -> ControlResult<()> {
        assert_eq!(self.checked.get(), 1);
        self.approved += 1;
        self.paths = edit.patch.set.keys().cloned().collect();
        let proposed = json!(edit.patch.set).to_string();
        assert!(!proposed.contains("PRIVATE") && !proposed.contains("private-command"));
        match self.mode {
            "decline" => return Err(AuthorityRefusal::new("permission_denied")),
            "revoke" => self.revoked.set(true),
            "race" | "create_race" => fs::write(self.file(), "concurrent: true\n").unwrap(),
            "removed" => fs::remove_file(self.file()).unwrap(),
            "locked_file" => {
                fs::write(self.home.join("config.yaml.lock.write"), "pending").unwrap()
            }
            _ => (),
        }
        Ok(())
    }
    fn committed(&mut self, s: Option<&str>, edit: &ToolEdit) {
        assert_eq!(self.checked.get(), 2);
        assert_eq!(self.approved, 1);
        let saved = read_config_doc(self.home).unwrap();
        assert_eq!(edit.patch.apply(&saved, &[]).unwrap(), saved);
        self.commits.push(s.map(String::from))
    }
}
fn body(session: bool) -> Value {
    let mut p = json!({"action":"enable","names":[" file ","extras","docs:find","unknown","missing:read","other:find","missing:edit"]});
    if session {
        p["session_id"] = json!(root())
    }
    p
}
fn scenario(mode: &str, session: bool) {
    let dir = Temp::new();
    let revoked = Cell::new(false);
    let mut lease = Lease::new(&dir.0, mode, &revoked);
    let mut base = Guard { revoked: &revoked };
    let mut t = link();
    let file = lease.file();
    let raw = config().to_string();
    match mode {
        "fresh" | "create_race" => (),
        "malformed" => fs::write(&file, "password: PRIVATE\nbad: [").unwrap(),
        "directory" => fs::create_dir(&file).unwrap(),
        "bad_filter" => {
            let mut v = config();
            v["mcp_servers"]["docs"]["tools"] = json!(1);
            fs::write(&file, v.to_string()).unwrap()
        }
        _ => fs::write(&file, raw.as_bytes()).unwrap(),
    }
    let before = fs::read(&file).ok();
    if session && mode != "detached" {
        let r = rpc(&mut t, &mut base, "session.resume", support::params());
        assert!(r.get("result").is_some(), "{r}")
    }
    let mut p = body(session);
    let mut locks = vec![];
    let mut profile = "work";
    let mut subject = "owner";
    let mut home = dir.0.as_path();
    match mode {
        "lock_mcp" => locks.push("mcp_servers.docs.tools.exclude"),
        "lock_cli" => locks.push("platform_toolsets"),
        "lock_agent" => locks.push("agent.disabled_toolsets"),
        "lock_metadata" => locks.push("known_plugin_toolsets.cli"),
        "other_lock" => locks.push("mcp_servers.docs.headers"),
        "wrong_profile" => profile = "other",
        "wrong_subject" => subject = "other",
        "relative" => home = Path::new("relative"),
        "draining" => t.draining(true),
        "closed" => t.close(),
        "foreign" => p["session_id"] = json!("other"),
        "blank_session" => p["session_id"] = json!(""),
        "null_session" => p["session_id"] = Value::Null,
        "extra" => p["cwd"] = json!("/"),
        "wrong_param" => p["profile"] = json!("another"),
        "profile" => p["profile"] = json!("work"),
        "invalid_action" => p["action"] = json!("remove"),
        "empty" => p["names"] = json!([]),
        "spaces" => p["names"] = json!([" ", "\n"]),
        "wrong_type" => p["names"] = json!(["file", 1]),
        "plugin_server" => p["names"] = json!(["file", "docs:find", "managed:write"]),
        "invalid_target" => p["names"] = json!(["file", "docs:find", "docs:"]),
        "missing" => p["names"] = json!(["none:a", "not_a_group"]),
        "disable" => {
            p["action"] = json!("disable");
            p["names"] = json!(["web", "docs:list", "db.v2:read"])
        }
        "repeat" => p["names"] = json!(["docs:find", "docs:find", "docs:find"]),
        "denied" => revoked.set(true),
        _ => (),
    }
    let g = groups();
    let plugin_servers = plugins();
    let settings = ToolSettings {
        home,
        subject,
        profile,
        catalog: catalog(&g),
        plugin_servers: &plugin_servers,
        locked: &locks,
        owner: &mut lease,
    };
    let prefs = ProfilePreferences::new("owner", "work", &dir.0).unwrap();
    let r = if session {
        let mut inner = WithToolSettings {
            host: &mut base,
            settings,
        };
        rpc(&mut t, &mut prefs.mount(&mut inner), METHOD, p)
    } else {
        let mut inner = prefs.mount(&mut base);
        rpc(
            &mut t,
            &mut WithToolSettings {
                host: &mut inner,
                settings,
            },
            METHOD,
            p,
        )
    };
    let wire = r.to_string();
    for private in [
        "PRIVATE",
        "private-command",
        "example.invalid",
        dir.0.to_str().unwrap(),
    ] {
        assert!(!wire.contains(private), "{r}")
    }
    if matches!(
        mode,
        "ok" | "disable" | "missing" | "profile" | "other_lock" | "repeat" | "fresh"
    ) {
        let v = &r["result"];
        assert_eq!(v["reset"], session, "{r}");
        assert!(v["info"].is_null());
        assert_eq!(lease.commits, [session.then(root)]);
        let saved = read_config_doc(&dir.0).unwrap();
        let enabled = g.for_platform(&saved, "cli", false).enabled.unwrap();
        assert_eq!(v["enabled_toolsets"], json!(enabled));
        match mode {
            "disable" => {
                assert!(!enabled.contains("web"));
                assert_eq!(
                    saved["mcp_servers"]["docs"]["tools"]["exclude"],
                    json!(["find", "write", "list"])
                );
                assert_eq!(
                    saved["mcp_servers"]["db.v2"]["tools"]["exclude"],
                    json!(["read"])
                );
            }
            "missing" => {
                assert_eq!(v["changed"], json!([]));
                assert_eq!(v["unknown"], json!(["not_a_group"]));
                assert_eq!(v["missing_servers"], json!(["none"]));
                assert_eq!(fs::read(&file).unwrap(), before.unwrap())
            }
            "repeat" => {
                assert_eq!(v["changed"], json!(["docs:find", "docs:find", "docs:find"]));
                assert_eq!(lease.paths, ["mcp_servers.docs.tools.exclude"])
            }
            "fresh" => {
                assert_eq!(v["missing_servers"], json!(["docs", "missing", "other"]));
                assert_eq!(v["changed"], json!(["file", "extras"]))
            }
            _ => {
                assert_eq!(
                    v["changed"],
                    json!(["file", "extras", "docs:find", "other:find"])
                );
                assert_eq!(v["unknown"], json!(["unknown"]));
                assert_eq!(v["missing_servers"], json!(["missing"]));
                assert_eq!(saved["agent"]["disabled_toolsets"], json!(["memory"]));
                assert_eq!(
                    saved["mcp_servers"]["docs"]["tools"]["exclude"],
                    json!(["write"])
                );
                assert!(enabled.contains("extras") && enabled.contains("file"));
            }
        }
        if mode != "fresh" {
            assert_eq!(saved["unrelated"], config()["unrelated"]);
            assert_eq!(
                saved["mcp_servers"]["docs"]["headers"],
                config()["mcp_servers"]["docs"]["headers"]
            );
            assert_eq!(saved["platform_toolsets"]["tui"], json!(["file"]));
        }
        return;
    }
    assert!(r.get("error").is_some(), "{mode}: {r}");
    assert!(lease.commits.is_empty());
    let reason = &r["error"]["message"];
    match mode {
        "race" | "create_race" | "removed" => assert_eq!(reason, "revision_conflict"),
        "stale" => assert_eq!(reason, "stale_generation"),
        "busy" | "busy_later" => assert_eq!(reason, "session_busy"),
        "decline" | "forbid" | "plugin_server" | "revoke" | "denied" => {
            assert_eq!(reason, "permission_denied")
        }
        "malformed" | "directory" | "locked_file" => assert_eq!(reason, "storage_unavailable"),
        "bad_filter" => assert_eq!(reason, "invalid_configuration"),
        _ => (),
    }
    match mode {
        "race" | "create_race" => {
            assert_eq!(fs::read_to_string(&file).unwrap(), "concurrent: true\n")
        }
        "removed" => assert!(!file.exists()),
        _ => assert_eq!(fs::read(&file).ok(), before),
    }
    if mode == "locked_file" {
        assert_eq!(
            fs::read_to_string(dir.0.join("config.yaml.lock.write")).unwrap(),
            "pending"
        )
    }
}
macro_rules! cases{
    ($($name:ident),*)=>{$(mod $name{
        #[test]fn conversation(){super::scenario(stringify!($name),true)}
        #[test]fn profile(){super::scenario(stringify!($name),false)}
    })*}
}
cases!(
    ok,
    disable,
    missing,
    profile,
    other_lock,
    repeat,
    fresh,
    race,
    create_race,
    removed,
    stale,
    busy,
    busy_later,
    decline,
    forbid,
    plugin_server,
    invalid_target,
    locked_file,
    lock_mcp,
    lock_cli,
    lock_agent,
    lock_metadata,
    malformed,
    bad_filter,
    directory,
    wrong_subject,
    wrong_profile,
    relative,
    wrong_param,
    draining,
    closed,
    foreign,
    blank_session,
    null_session,
    extra,
    invalid_action,
    empty,
    spaces,
    wrong_type
);
#[test]
fn unsubscribed() {
    scenario("detached", true)
}
#[test]
fn revoked_before_access() {
    scenario("denied", true)
}
#[test]
fn revoked_after_approval() {
    scenario("revoke", true)
}
#[test]
fn no_legacy_mutation() {
    let mut t = link();
    let mut base = Guard {
        revoked: &Cell::new(false),
    };
    assert_eq!(
        rpc(&mut t, &mut base, METHOD, body(false))["error"]["message"],
        "unknown_method"
    )
}
#[test]
fn control_and_read_are_both_required() {
    let dir = Temp::new();
    let revoked = Cell::new(false);
    let mut lease = Lease::new(&dir.0, "", &revoked);
    let g = groups();
    let mut settings = ToolSettings {
        home: &dir.0,
        subject: "owner",
        profile: "work",
        catalog: catalog(&g),
        plugin_servers: &plugins(),
        locked: &[],
        owner: &mut lease,
    };
    for a in [
        actor(&["read"]),
        actor(&["control"]),
        actor(&["approve", "submit"]),
        actor(&[]),
    ] {
        for session in [false, true] {
            assert!(settings
                .configure(&a, &body(session), &Host::default())
                .is_err())
        }
    }
    assert_eq!(lease.checked.get(), 0);
    assert!(!lease.file().exists());
}
