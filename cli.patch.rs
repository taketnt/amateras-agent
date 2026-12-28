use amateras_agent::{persistence::core::keys, session_keys};
use serde_json::json;

pub(super) fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, flag, _, _] if cmd == "chat" && flag == "--session" => {
            super::run_original(args)?;
            if let Some(raw) = std::env::var_os("AMATERAS_AUTO_ARCHIVE_DAYS") {
                match raw.to_str().and_then(|v| v.parse::<u32>().ok()) {
                    Some(days) if days > 0 => match super::state_db(false) {
                        Ok(path) => {
                            let report =
                                amateras_agent::session_retention::run_auto_archive(&path, days);
                            if let Some(e) = report["error"].as_str() {
                                eprintln!("auto archive: {e}");
                            }
                        }
                        Err(e) => eprintln!("auto archive: {e}"),
                    },
                    _ => eprintln!("invalid AMATERAS_AUTO_ARCHIVE_DAYS"),
                }
            }
        }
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
