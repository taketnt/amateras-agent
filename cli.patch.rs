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
        [cmd, path] if cmd == "check-write" => {
            use amateras_agent::security_guidance::{inspect, Mode, Report, MAX_BYTES};
            use std::io::Read;
            let mut bytes = Vec::new();
            std::io::stdin()
                .lock()
                .take(MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| "input read failed")?;
            let report = inspect(path.as_ref(), &bytes);
            let (status, items) = match &report {
                Report::Checked(items) => ("checked", items.as_slice()),
                Report::TooLarge => ("too_large", &[][..]),
                Report::InvalidUtf8 => ("invalid_utf8", &[][..]),
                Report::Binary => ("binary", &[][..]),
            };
            let findings: Vec<_> = items
                .iter()
                .take(32)
                .map(|i| json!({"id":i.id,"line":i.line,"advice":i.advice}))
                .collect();
            println!(
                "{}",
                json!({"status":status,"count":items.len(),"findings":findings})
            );
            if !report.permits(Mode::Block) {
                return Err("write check did not pass".into());
            }
        }
        [cmd, id, prompt] if cmd == "step" => {
            let mut session = super::open_session(id, true)?;
            match session.turn(prompt, &mut super::Stdio::terminal(false), 1) {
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
            println!("amateras check-write PATH < CONTENT\namateras profile KEY\namateras step ID PROMPT");
        }
        [cmd] if cmd == "--version" => {
            println!(
                "amateras {} (extended)",
                amateras_agent::hermes_cli::version_info::get_version_info(false).display_version()
            )
        }
        _ => return super::run_original(args),
    }
    Ok(())
}
