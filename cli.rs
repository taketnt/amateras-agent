#![forbid(unsafe_code)]
use amateras_agent::agent::session_persistence::Session;
use amateras_agent::amateras_constants::state_db;
use amateras_agent::{native::stdio::Stdio, Agent};
use serde_json::json;

fn open_session(id: &str, create: bool) -> Result<Session, String> {
    Session::open(&state_db(create)?, id, create)
}

#[cfg(feature = "extended")]
#[path = "cli.patch.rs"]
mod patch;

#[cfg(feature = "extended")]
use patch::run;
#[cfg(not(feature = "extended"))]
use run_original as run;

fn run_original(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, flag, id, prompt] if cmd == "chat" && flag == "--session" => {
            let answer = open_session(id, true)?.turn(prompt, &mut Stdio, 12)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd, id] if cmd == "status" => {
            println!("{}", open_session(id, false)?.status());
        }
        [cmd, id] if cmd == "resume" => {
            let answer = open_session(id, false)?.resume(&mut Stdio)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd, prompt] if cmd == "chat" => {
            let answer = Agent::default().turn(prompt, &mut Stdio, 12)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd] if cmd == "--help" => {
            println!("amateras chat [--session ID] PROMPT (JSON Lines over stdio)");
            println!("amateras status ID");
            println!("amateras resume ID");
        }
        [cmd] if cmd == "--version" => {
            println!("amateras {} (original)", env!("CARGO_PKG_VERSION"))
        }
        _ => return Err("usage: amateras chat PROMPT".into()),
    }
    Ok(())
}
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
