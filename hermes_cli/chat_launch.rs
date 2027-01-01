//! Local chat command and read-only exit summary. Never launch a process here.
use crate::persistence::sqlite::conversation::_store::{
    sessions::{get_session, parse_model_config, resolve_session_id},
    sql_common::in_one_read,
};
use rusqlite::Connection;
use serde_json::Value;
use std::{collections::HashSet, ffi::OsString, io};

pub fn amateras_command(args: &[OsString]) -> io::Result<Vec<OsString>> {
    let launcher = std::env::current_exe()?;
    let mut command = Vec::with_capacity(args.len() + 1);
    command.push(launcher.into_os_string());
    command.extend_from_slice(args);
    Ok(command)
}

pub fn short_resume_id(db: &Connection, id: &str) -> String {
    if id.starts_with("local-") && id.chars().count() > 22 {
        let short: String = id.chars().take(22).collect();
        if resolve_session_id(db, &short).ok().flatten().as_deref() == Some(id) {
            return short;
        }
    }
    id.to_owned()
}

fn count(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or_default()
}

fn branch_tokens(db: &Connection, id: &str, mut row: Value) -> rusqlite::Result<[u128; 5]> {
    let keys = [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "reasoning_tokens",
    ];
    let mut totals = [0u128; 5];
    let mut seen = HashSet::from([id.to_owned()]);
    loop {
        for (slot, key) in totals.iter_mut().zip(keys) {
            *slot += u128::from(count(&row[key]));
        }
        let config = parse_model_config(&row["model_config"]);
        let Some(parent) = config["_branched_from"].as_str().filter(|s| !s.is_empty()) else {
            break;
        };
        if !seen.insert(parent.to_owned()) {
            break;
        }
        let Some(next) = get_session(db, parent)? else {
            break;
        };
        row = next;
    }
    Ok(totals)
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn argument(text: &str) -> String {
    if !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
    {
        text.to_owned()
    } else {
        format!("'{}'", clean(text).replace('\'', "'\\''"))
    }
}

/// Use a connection selected for the active profile. The caller supplies an already
/// sanitized storage notice if the latest answer could not be saved.
pub fn print_exit_summary(
    db: &Connection,
    session_id: &str,
    command: &str,
    profile: &str,
    unsaved: Option<&str>,
    mut print: impl FnMut(&str),
) {
    let summary = in_one_read(db, |db| {
        let Some(row) = get_session(db, session_id)? else {
            return Ok(None);
        };
        let messages = count(row.get("message_count").unwrap_or(&row["row_count"]));
        if messages == 0 {
            return Ok(None);
        }
        let title = row["title"].as_str().map(clean).unwrap_or_default();
        let id = short_resume_id(db, session_id);
        let tokens = branch_tokens(db, session_id, row)?;
        Ok(Some((id, title, messages, tokens)))
    });
    let Ok(Some((id, title, messages, [input, output, read, written, reasoning]))) = summary else {
        return;
    };
    let flag = match profile {
        "default" | "custom" | "" => String::new(),
        _ => format!(" -p {}", argument(profile)),
    };
    if let Some(notice) = unsaved.filter(|s| !s.is_empty()) {
        print(&format!("\n{}", clean(notice)));
    } else {
        print(&format!(
            "\nResume this session\n  {command} --resume {}{flag}",
            argument(&id)
        ));
        if !title.is_empty() {
            let quoted = if title.contains(['"', '$', '\u{60}', '\\']) {
                argument(&title)
            } else {
                format!("\"{title}\"")
            };
            print(&format!("  {command} -c {quoted}{flag}"));
        }
    }
    print(&format!("\nSession:        {}", clean(&id)));
    if !title.is_empty() {
        print(&format!("Title:          {title}"));
    }
    print(&format!("Messages:       {messages}"));
    let cache = read + written;
    let total = input + output + cache + reasoning;
    print(&format!(
        "Tokens:         {total} (in {input}, out {output}, cache {cache}, reasoning {reasoning})"
    ));
}

crate::native::inputs::required! {
    Tokens {
        cache_read,
        cache_write,
        input,
        output,
        reasoning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abbreviation_requires_a_unique_prefix() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE sessions(id TEXT, started_at REAL)")?;
        let id = "local-0000000000000000abc";
        db.execute("INSERT INTO sessions VALUES (?,0)", [id])?;
        assert_eq!(short_resume_id(&db, id), &id[..22]);
        db.execute(
            "INSERT INTO sessions VALUES (?,0)",
            ["local-0000000000000000def"],
        )?;
        assert_eq!(short_resume_id(&db, id), id);
        Ok(())
    }

    #[test]
    fn counts_branch_ancestors_once_and_suppresses_unsaved_resume_commands() -> rusqlite::Result<()>
    {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            r#"
            CREATE TABLE system_prompts(hash TEXT, prompt TEXT);
            CREATE TABLE sessions(id TEXT, title TEXT, system_prompt TEXT, system_prompt_hash TEXT,
                tool_names TEXT, model_config TEXT, row_count INTEGER, input_tokens INTEGER);
            INSERT INTO sessions VALUES
                ('a','question',NULL,NULL,NULL,'{"_branched_from":"b"}',2,10),
                ('b','prior',NULL,NULL,NULL,'{"_branched_from":"a"}',1,5);
        "#,
        )?;
        let mut text = String::new();
        print_exit_summary(&db, "a", "amateras", "dev", Some("not saved"), |line| {
            text.push_str(line)
        });
        assert!(text.contains("not saved") && !text.contains("--resume"));
        assert!(text.contains("15 (in 15"));
        assert!(text.contains("Messages:       2"));
        Ok(())
    }
}
