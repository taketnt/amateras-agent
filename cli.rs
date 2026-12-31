#![forbid(unsafe_code)]
use amateras_agent::agent::session_persistence::Session;
use amateras_agent::amateras_constants::state_db;
use amateras_agent::hermes_cli::main::{finish_cli_session, resolve_resume};
use amateras_agent::{native::stdio::Stdio, Agent};
use serde_json::json;
use std::io::IsTerminal;

fn open_session(id: &str, create: bool) -> Result<Session, String> {
    let path = state_db(create)?;
    match std::env::var("AMATERAS_MAX_RESUME_MESSAGES") {
        Ok(s) => Session::open_with_limit(
            &path,
            id,
            create,
            s.parse()
                .map_err(|_| "invalid AMATERAS_MAX_RESUME_MESSAGES")?,
        ),
        Err(std::env::VarError::NotPresent) => Session::open(&path, id, create),
        Err(_) => Err("invalid AMATERAS_MAX_RESUME_MESSAGES".into()),
    }
}

#[cfg(feature = "extended")]
#[path = "cli.patch.rs"]
mod patch;

#[cfg(feature = "extended")]
use patch::run;
#[cfg(not(feature = "extended"))]
use run_original as run;

fn selected_chat(flag: &str, args: &[String]) -> Result<(), String> {
    let continuing = matches!(flag, "-c" | "--continue");
    let (names, prompt) = match args.split_last() {
        Some((prompt, before))
            if before
                .last()
                .is_some_and(|s| matches!(s.as_str(), "-q" | "--query")) =>
        {
            (&before[..before.len() - 1], Some(prompt))
        }
        _ => (args, None),
    };
    if names.iter().any(|arg| arg.starts_with('-')) || (!continuing && names.is_empty()) {
        return Err(
            "expected --resume ID or --continue [TITLE] followed by optional -q PROMPT".into(),
        );
    }
    let name = (!names.is_empty()).then(|| names.join(" "));
    let id = resolve_resume(name.as_deref(), continuing)?;
    let mut session = open_session(&id, false)?;
    if let Some(prompt) = prompt {
        let answer = session.turn(prompt, &mut Stdio::terminal(false), 12)?;
        println!("{}", json!({"answer":answer}));
        drop(session);
        finish_cli_session(&id, std::io::stderr().is_terminal());
    } else {
        println!("{}", json!({"session_id":id,"status":session.status()}));
    }
    Ok(())
}

fn run_original(args: &[String]) -> Result<(), String> {
    match args {
        [flag, tail @ ..] if matches!(flag.as_str(), "--resume" | "-r" | "--continue" | "-c") => {
            selected_chat(flag, tail)?;
        }
        [cmd, flag, tail @ ..]
            if cmd == "chat"
                && matches!(flag.as_str(), "--resume" | "-r" | "--continue" | "-c") =>
        {
            selected_chat(flag, tail)?;
        }
        [cmd, rest @ ..]
            if rest
                .last()
                .is_some_and(|s| matches!(s.as_str(), "-h" | "--help"))
                && amateras_agent::hermes_cli::subcommands::_registry::parser(cmd).is_some() =>
        {
            use amateras_agent::hermes_cli::subcommands::{_registry, _shared::Parsed};
            let words = args.iter().map(String::as_str).collect::<Vec<_>>();
            match _registry::parse(&words)? {
                Parsed::Help(text) => println!("{text}"),
                Parsed::Args(_) => return Err("help flag was part of the command arguments".into()),
            }
        }
        [cmd, rest @ ..]
            if matches!(
                cmd.as_str(),
                "kanban"
                    | "project"
                    | "projects"
                    | "approvals"
                    | "cron"
                    | "pairing"
                    | "checkpoints"
            ) =>
        {
            let words = rest.iter().map(String::as_str).collect::<Vec<_>>();
            let result = if cmd == "cron" {
                amateras_agent::hermes_cli::cron::run(&words)
            } else if cmd == "pairing" {
                amateras_agent::hermes_cli::pairing::run(&words)
            } else if cmd == "checkpoints" {
                amateras_agent::hermes_cli::checkpoints::run(&words)
            } else if cmd == "approvals" {
                amateras_agent::hermes_cli::subcommands::approvals::run(&words)
            } else if cmd == "kanban" {
                amateras_agent::hermes_cli::kanban::run(&words)
            } else {
                amateras_agent::hermes_cli::projects_cmd::run(&words)
            };
            match result {
                Ok(out) => {
                    if !out.is_empty() {
                        print!("{out}");
                        if !out.ends_with('\n') {
                            println!();
                        }
                    }
                }
                Err((code, error)) => {
                    eprintln!("{error}");
                    std::process::exit(code)
                }
            }
        }
        [cmd, ..] if cmd == "model" => {
            let home = amateras_agent::amateras_constants::get_amateras_home()?;
            let words = args.iter().map(String::as_str).collect::<Vec<_>>();
            amateras_agent::hermes_cli::model_setup_flows::model_command(&home, &words)?;
        }
        [cmd, rest @ ..] if cmd == "slack" => {
            amateras_agent::hermes_cli::subcommands::slack::run(rest)?
        }
        [cmd, port] if cmd == "gateway" => amateras_agent::gateway::platforms::api_server::serve(
            port.parse().map_err(|_| "invalid port")?,
        )?,
        [cmd, rest @ ..]
            if matches!(
                cmd.as_str(),
                "bundles" | "completion" | "skin" | "skills" | "verify"
            ) =>
        {
            use amateras_agent::hermes_cli::{
                bundles, completion, skills_hub, skin_cmd, verify_cmd,
            };
            let words = rest.iter().map(String::as_str).collect::<Vec<_>>();
            let response = match cmd.as_str() {
                "bundles" => bundles::run(&words),
                "completion" => completion::run(&words),
                "skin" => skin_cmd::run(&words),
                "skills" => skills_hub::run(&words),
                "verify" => verify_cmd::run(&words),
                _ => unreachable!(),
            };
            match response {
                Ok(out) => {
                    print!("{out}");
                    if !out.is_empty() && !out.ends_with('\n') {
                        println!();
                    }
                }
                Err((code, message)) => {
                    eprintln!("{message}");
                    std::process::exit(code);
                }
            }
        }
        [cmd, flag, id, prompt]
            if cmd == "chat" && flag == "--provider" && id == amateras_agent::directsdk::ID =>
        {
            let answer =
                Agent::default().turn(prompt, &mut amateras_agent::directsdk::DirectSdk, 1)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd, flag, id, session_flag, session_id, prompt]
            if cmd == "chat"
                && flag == "--provider"
                && id == amateras_agent::directsdk::ID
                && session_flag == "--session" =>
        {
            let answer = open_session(session_id, true)?.turn(
                prompt,
                &mut amateras_agent::directsdk::DirectSdk,
                1,
            )?;
            println!("{}", json!({"answer":answer}));
            finish_cli_session(session_id, std::io::stderr().is_terminal());
        }
        [cmd, flag, id, prompt] if cmd == "chat" && flag == "--session" => {
            let answer = open_session(id, true)?.turn(prompt, &mut Stdio::terminal(false), 12)?;
            println!("{}", json!({"answer":answer}));
            finish_cli_session(id, std::io::stderr().is_terminal());
        }
        [cmd, id] if cmd == "status" => {
            println!("{}", open_session(id, false)?.status());
        }
        [cmd, rest @ ..] if matches!(cmd.as_str(), "sessions" | "-q" | "--query" | "memory") => {
            use amateras_agent::hermes_cli::{cli_single_query, main_agent_cmds, sessions_cmd};
            let words = rest.iter().map(String::as_str).collect::<Vec<_>>();
            let result = match cmd.as_str() {
                "sessions" => sessions_cmd::run(&words),
                "memory" => {
                    main_agent_cmds::run(&args.iter().map(String::as_str).collect::<Vec<_>>())
                }
                _ => cli_single_query::run(&words),
            };
            match result {
                Ok(text) => {
                    if !text.is_empty() {
                        print!("{text}");
                        if !text.ends_with('\n') {
                            println!();
                        }
                    }
                }
                Err((code, message)) => {
                    eprintln!("{message}");
                    std::process::exit(code)
                }
            }
        }
        [cmd, id] if cmd == "stop" => {
            let mut session = open_session(id, false)?;
            session.stop()?;
            println!("{}", session.status());
        }
        [cmd, id] if cmd == "pin" || cmd == "unpin" => {
            let pinned = cmd == "pin";
            amateras_agent::persistence::sqlite::conversation::sessions::set_pinned(
                &state_db(false)?,
                id,
                pinned,
            )?;
            println!("{}", json!({"id":id,"pinned":pinned}));
        }
        [cmd, section, rest @ ..] if cmd == "setup" && section == "terminal" => {
            let home = amateras_agent::amateras_constants::get_amateras_home()?;
            let words = rest.iter().map(String::as_str).collect::<Vec<_>>();
            let registry = amateras_agent::terminal_backends::backends::BackendRegistry::default();
            println!(
                "{}",
                amateras_agent::hermes_cli::setup_terminal::terminal_command(
                    &home, &registry, &words,
                )?
            );
        }
        [cmd, ..] if cmd == "config" => {
            let home = amateras_agent::amateras_constants::get_amateras_home()?;
            let words = args.iter().map(String::as_str).collect::<Vec<_>>();
            let result = amateras_agent::hermes_cli::config::config_command(&home, &words)?;
            println!("{result}");
        }
        [cmd, id] if cmd == "unarchive" => {
            amateras_agent::session_retention::unarchive_session(&state_db(false)?, id)?;
            println!("{}", json!({"restored":id}));
        }
        [cmd, days, flags @ ..]
            if cmd == "archive" && (flags.is_empty() || flags == ["--apply"]) =>
        {
            let apply = !flags.is_empty();
            let ids = amateras_agent::session_retention::archive_sessions(
                &state_db(false)?,
                days.parse().map_err(|_| "invalid days")?,
                apply,
            )?;
            println!("{}", json!({"applied":apply,"sessions":ids}));
        }
        [cmd, id] if cmd == "resume" => {
            let answer = open_session(id, false)?.resume(&mut Stdio::terminal(false))?;
            println!("{}", json!({"answer":answer}));
            finish_cli_session(id, std::io::stderr().is_terminal());
        }
        [cmd, flag, prompt] if cmd == "chat" && flag == "--stream-events" => {
            use amateras_agent::native::stdio::StreamEvent;
            use std::io::Write;
            let mut provider = Stdio::with_stream_events(|event| {
                let row = match event {
                    StreamEvent::Text(text) => json!({"event":"text","text":text}),
                    StreamEvent::ToolStarted(name) => json!({"event":"tool_started","name":name}),
                    StreamEvent::Warning(text) => json!({"event":"warning","text":text}),
                    StreamEvent::Wait(text) => json!({"event":"wait","text":text}),
                };
                let _ = writeln!(std::io::stderr().lock(), "{row}");
            });
            let answer = Agent::default().turn(prompt, &mut provider, 12)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd, prompt] if cmd == "chat" => {
            let answer = Agent::default().turn(prompt, &mut Stdio::terminal(false), 12)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd] if cmd == "--help" => {
            println!("amateras --tui [--gateway amateras|hermes | --url WS_URL]");
            println!("amateras --cli [COMMAND]");
            println!("amateras chat --stream-events PROMPT (progress JSON Lines on stderr)");
            println!("amateras chat [--session ID] PROMPT (JSON Lines over stdio)");
            println!(
                "amateras chat --provider {} [--session ID] PROMPT",
                amateras_agent::directsdk::ID
            );
            println!("amateras cron [action] [options]");
            println!("amateras pairing <list|approve|revoke|clear-pending>");
            println!("amateras checkpoints [status|list|prune|clear|clear-legacy] [options]");
            println!("amateras status ID");
            println!("amateras gateway PORT");
            println!("amateras model");
            println!("amateras slack manifest [--write [PATH]]");
            println!("amateras --resume ID|latest [-q PROMPT]");
            println!("amateras --continue [ID|TITLE] [-q PROMPT]");
            println!("amateras resume ID");
            println!("amateras update --plan | --check-state-compat (local only)");
            println!(
                "amateras update --check [--branch NAME | --channel stable|canary] (public GitHub)"
            );
            println!("amateras stop ID");
            println!("amateras approvals <test|suggest> [options]");
            println!("amateras project <action> [options]");
            println!("amateras kanban [--board SLUG] <action>");
            println!("amateras completion [bash|zsh|fish]");
            println!("amateras skin [list|use|set]");
            println!("amateras setup terminal [--list | BACKEND [options] [--apply]]");
            println!("amateras skills <list|search|browse|inspect|config>");
            println!("amateras bundles <list|show|create|delete|reload>");
            println!("amateras verify [PATH] --detect-only [--save] [--json]");
            println!("amateras config [show|get|set|unset|patch|check|migrate|path|env-path]");
            println!("amateras archive DAYS [--apply]");
            println!("amateras unarchive ID");
            println!("amateras pin ID\namateras unpin ID");
            println!("amateras sessions [list|browse|stats|rename|pin|unpin|pinned]");
            println!("amateras -q PROMPT [--session ID] [--quiet] [--usage-file PATH]");
            println!("amateras memory reset [--target all|memory|user] [--yes]");
        }
        [cmd, ..] if cmd == "update" => {
            let words = args.iter().map(String::as_str).collect::<Vec<_>>();
            let (message, code) = amateras_agent::hermes_cli::update_cmd::update_command(&words)?;
            println!("{message}");
            if code != 0 {
                std::process::exit(code);
            }
        }
        [cmd] if cmd == "--version" => {
            println!(
                "amateras {} (original)",
                amateras_agent::hermes_cli::version_info::get_version_info(false).display_version()
            )
        }
        [cmd, ..] if amateras_agent::hermes_cli::subcommands::_registry::parser(cmd).is_some() => {
            use amateras_agent::hermes_cli::subcommands::{_registry, _shared::Parsed};
            let words = args.iter().map(String::as_str).collect::<Vec<_>>();
            match _registry::parse(&words)? {
                Parsed::Help(text) => println!("{text}"),
                Parsed::Args(_) => {
                    return Err(format!("{cmd} requires a registered execution handler"))
                }
            }
        }
        _ => return Err("usage: amateras chat PROMPT".into()),
    }
    Ok(())
}
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let Err(e) = amateras_agent::hermes_cli::main_tui_launch::dispatch(&args, run) {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
