#![forbid(unsafe_code)]
use amateras_agent::{native::stdio::Stdio, persistence::core::keys, session_keys, Agent};
use serde_json::json;
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, prompt] if cmd == "chat" => {
            let answer = Agent::default().turn(prompt, &mut Stdio, 12)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd, key] if cmd == "profile" => println!(
            "{}",
            json!({"gateway":session_keys::profile_from_session_key(key),"storage":keys::session_key_profile(key)})
        ),
        [cmd] if cmd == "--help" => {
            println!("amateras chat PROMPT (JSON Lines over stdio) | profile KEY")
        }
        _ => return Err("usage: amateras chat PROMPT | profile KEY".into()),
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
