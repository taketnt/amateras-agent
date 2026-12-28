#![forbid(unsafe_code)]
use amateras_agent::{native::stdio::Stdio, Agent};
use serde_json::json;

#[cfg(feature = "extended")]
#[path = "cli.patch.rs"]
mod patch;

#[cfg(feature = "extended")]
use patch::run;
#[cfg(not(feature = "extended"))]
use run_original as run;

fn run_original(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, prompt] if cmd == "chat" => {
            let answer = Agent::default().turn(prompt, &mut Stdio, 12)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd] if cmd == "--help" => println!("amateras chat PROMPT (JSON Lines over stdio)"),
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
