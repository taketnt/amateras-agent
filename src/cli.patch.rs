use amateras_agent::{persistence::core::keys, session_keys};
use serde_json::json;

pub(super) fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, key] if cmd == "profile" => println!(
            "{}",
            json!({"gateway":session_keys::profile_from_session_key(key),"storage":keys::session_key_profile(key)})
        ),
        [cmd] if cmd == "--help" => {
            super::run_original(args)?;
            println!("amateras profile KEY");
        }
        [cmd] if cmd == "--version" => {
            println!("amateras {} (extended)", env!("CARGO_PKG_VERSION"))
        }
        _ => return super::run_original(args),
    }
    Ok(())
}
