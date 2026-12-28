use amateras_agent::{persistence::core::keys, session_keys};
use serde_json::json;

pub(super) fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, id, prompt] if cmd == "step" => {
            let mut session = super::open_session(id, true)?;
            match session.turn(prompt, &mut super::Stdio, 1) {
                Ok(answer) => println!("{}", json!({"answer":answer})),
                Err(e)
                    if e == "step budget exhausted" && session.status()["phase"] == "results" =>
                {
                    println!("{}", session.status())
                }
                Err(e) => return Err(e),
            }
        }
        [cmd, key] if cmd == "profile" => println!(
            "{}",
            json!({"gateway":session_keys::profile_from_session_key(key),"storage":keys::session_key_profile(key)})
        ),
        [cmd] if cmd == "--help" => {
            super::run_original(args)?;
            println!("amateras profile KEY\namateras step ID PROMPT");
        }
        [cmd] if cmd == "--version" => {
            println!("amateras {} (extended)", env!("CARGO_PKG_VERSION"))
        }
        _ => return super::run_original(args),
    }
    Ok(())
}
