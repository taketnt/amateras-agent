//! Route only commands whose state is owned by the explicitly bound gateway.
use crate::gateway::platform_registry::core_ships_platform;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Local,
    Handled,
    ExitSession,
}

pub const REFUSED: &[&str] = &[];

#[derive(Debug)]
pub struct GatewayClientError {
    pub message: String,
    pub detail: Option<String>,
}

type Result<T> = std::result::Result<T, GatewayClientError>;

/// The existing authorized session connection. Only public diagnostic text may
/// be returned in errors. The local environment is never sent to the owner.
pub trait Connection {
    fn call(&mut self, method: &str, args: Value) -> Result<Value>;
}

pub struct Handoff<'a> {
    connection: &'a mut dyn Connection,
    id: &'a str,
}

impl Handoff<'_> {
    pub fn read_state(&mut self) -> Result<Value> {
        self.connection
            .call("handoff.state", json!({"session_id":self.id}))
    }

    pub fn fail_pending(&mut self, reason: &str) -> Result<Value> {
        self.connection
            .call("handoff.fail", json!({"session_id":self.id,"error":reason}))
    }
}

pub trait Cli {
    fn session_id(&self) -> &str;
    fn agent_running(&self) -> bool;
    fn reload_local_env(&mut self) -> Result<()>;
    fn print(&mut self, key: &str, fields: Value);
    fn print_session_diff(&mut self, result: &Value, stat_only: bool);
    /// The CLI owns its existing two-phase wait. False means the session moved.
    fn handoff_wait(&mut self, platform: &str, id: &str, pending: &mut Handoff<'_>)
        -> Result<bool>;
}

fn route(
    cli: &mut dyn Cli,
    connection: &mut dyn Connection,
    canonical: &str,
    cmd: &str,
) -> Result<Verdict> {
    let id = cli.session_id().to_owned();
    match canonical {
        "diff" => {
            let args = cmd.split_once(' ').map_or("", |(_, s)| s);
            if !args
                .split_whitespace()
                .any(|s| s.eq_ignore_ascii_case("session"))
            {
                return Ok(Verdict::Local);
            }
            let reply = connection.call("rollback.session_diff", json!({"session_id":id}))?;
            if reply["enabled"] == true {
                let stat = args
                    .split_whitespace()
                    .any(|s| s.eq_ignore_ascii_case("--stat") || s.eq_ignore_ascii_case("stat"));
                cli.print_session_diff(&reply, stat);
            } else {
                cli.print("diff.not_enabled", json!({}));
            }
        }
        "reload" => {
            if cmd.split_whitespace().nth(1).is_some() {
                return Ok(Verdict::Local);
            }
            cli.reload_local_env()?;
            let reply = connection.call("reload.env", json!({"session_id":id}))?;
            let count = reply["updated"].as_u64().unwrap_or_default();
            cli.print("cli.reload.env_reloaded", json!({"count":count}));
        }
        "handoff" => {
            let platform = cmd
                .split_once(char::is_whitespace)
                .map_or("", |(_, s)| s.trim())
                .to_lowercase();
            if platform.is_empty() {
                for key in [
                    "handoff.usage",
                    "handoff.usage_detail_1",
                    "handoff.usage_detail_2",
                ] {
                    cli.print(key, json!({}));
                }
                return Ok(Verdict::Handled);
            }
            if cli.agent_running() {
                cli.print("shared.agent_busy", json!({"command":"/handoff"}));
                return Ok(Verdict::Handled);
            }
            if !core_ships_platform(&platform) || platform == "api_server" {
                cli.print("handoff.usage", json!({}));
                return Ok(Verdict::Handled);
            }
            let queued = connection.call(
                "handoff.request",
                json!({"session_id":id,"platform":platform}),
            )?;
            let title: String = id.chars().take(8).collect();
            let home = queued["home_name"].as_str().unwrap_or_default();
            cli.print(
                "handoff.queued",
                json!({"title":title,"platform":platform,"home":home}),
            );
            cli.print("handoff.waiting", json!({}));
            let mut pending = Handoff {
                connection,
                id: &id,
            };
            if !cli.handoff_wait(&platform, &id, &mut pending)? {
                return Ok(Verdict::ExitSession);
            }
        }
        _ => return Ok(Verdict::Local),
    }
    Ok(Verdict::Handled)
}

pub fn run(
    cli: &mut dyn Cli,
    connection: Option<&mut dyn Connection>,
    canonical: &str,
    cmd: &str,
) -> Verdict {
    let Some(connection) = connection else {
        return Verdict::Local;
    };
    match route(cli, connection, canonical, cmd.trim()) {
        Ok(v) => v,
        Err(e) => {
            let detail = e.detail.filter(|s| !s.is_empty()).unwrap_or(e.message);
            cli.print("error", json!({"text":format!("  /{canonical}: {detail}")}));
            Verdict::Handled
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        enabled,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Args {
        session ["session"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Queued {
        home_name => "",
    }
}

crate::native::inputs::checks! {
    Result {
        has_enabled ["enabled"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        output: Vec<String>,
    }

    impl Connection for Fake {
        fn call(&mut self, method: &str, args: Value) -> Result<Value> {
            assert_eq!(args["session_id"], "s");
            self.calls.push(method.into());
            if method == "reload.env" {
                return Err(GatewayClientError {
                    message: "invalid".into(),
                    detail: Some("unavailable".into()),
                });
            }
            Ok(json!({"enabled":true}))
        }
    }

    impl Cli for Fake {
        fn session_id(&self) -> &str {
            "s"
        }
        fn agent_running(&self) -> bool {
            false
        }
        fn reload_local_env(&mut self) -> Result<()> {
            self.output.push("reload".into());
            Ok(())
        }
        fn print(&mut self, key: &str, fields: Value) {
            self.output
                .push(fields["text"].as_str().unwrap_or(key).into());
        }
        fn print_session_diff(&mut self, _: &Value, stat: bool) {
            assert!(stat);
            self.output.push("stat".into());
        }
        fn handoff_wait(&mut self, _: &str, _: &str, pending: &mut Handoff<'_>) -> Result<bool> {
            pending.read_state()?;
            Ok(false)
        }
    }

    #[test]
    fn local_modes_and_remote_refusal() {
        let mut cli = Fake::default();
        let mut conn = Fake::default();
        let mut call = |name, cmd| run(&mut cli, Some(&mut conn), name, cmd);
        assert_eq!(call("diff", "/diff --stat"), Verdict::Local);
        assert_eq!(call("reload", "/reload skills"), Verdict::Local);
        assert_eq!(call("diff", "/diff SESSION stat"), Verdict::Handled);
        assert_eq!(call("reload", "/reload"), Verdict::Handled);
        assert_eq!(conn.calls, ["rollback.session_diff", "reload.env"]);
        assert_eq!(cli.output, ["stat", "reload", "  /reload: unavailable"]);
    }

    #[test]
    fn completed_handoff_exits_and_unsupported_platform_stays_local() {
        let mut cli = Fake::default();
        let mut conn = Fake::default();
        let mut call = |cmd| run(&mut cli, Some(&mut conn), "handoff", cmd);
        assert_eq!(call("/handoff unsupported"), Verdict::Handled);
        assert_eq!(call("/handoff Slack"), Verdict::ExitSession);
        assert_eq!(conn.calls, ["handoff.request", "handoff.state"]);
    }
}
