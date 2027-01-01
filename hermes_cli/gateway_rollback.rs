//! The gateway owns checkpoints. A restore must be authorized by its connection
//! before any change. The CLI adopts history only after a successful rewind.
use super::gateway_cli_commands::{Connection, GatewayClientError};
use serde_json::{json, Value};

pub trait Client {
    fn session_id(&self) -> &str;
    fn terminal_cwd(&self) -> &str;
    fn translate(&self, key: &str, fields: Value) -> String;
    fn print(&mut self, text: &str);
    fn adopt_snapshot(&mut self, snapshot: &Value, history: Vec<Value>);
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

pub fn checkpoint_rows(result: &Value) -> Vec<Value> {
    result["checkpoints"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let hash = text(row, "hash");
            let short: String = hash.chars().take(7).collect();
            json!({
                "hash":hash,"short_hash":short,
                "timestamp":text(row,"timestamp"),"reason":text(row,"message"),
            })
        })
        .collect()
}

fn listing(result: &Value, cwd: &str) -> String {
    let rows = checkpoint_rows(result);
    if rows.is_empty() {
        return format!("No checkpoints found for {cwd}");
    }
    let mut lines = vec![format!("📸 Checkpoints for {cwd}:\n")];
    for (idx, row) in rows.iter().enumerate() {
        let timestamp = text(row, "timestamp");
        let when = if let Some((date, time)) = timestamp.split_once('T') {
            let hm: String = time
                .chars()
                .take_while(|&c| !matches!(c, '+' | '-'))
                .take(5)
                .collect();
            format!("{date} {hm}")
        } else {
            timestamp.into()
        };
        lines.push(format!(
            "  {}. {}  {when}  {}",
            idx + 1,
            text(row, "short_hash"),
            text(row, "reason")
        ));
    }
    lines.push("\n  /rollback <N>             restore to checkpoint N".into());
    lines.push("  /rollback diff <N>        preview changes since checkpoint N".into());
    lines.push("  /rollback <N> <file>      restore a single file from checkpoint N".into());
    lines.join("\n")
}

fn note(cli: &mut dyn Client, key: &str, fields: Value) {
    let translated = cli.translate(&format!("cli.commands.rollback.{key}"), fields);
    for line in translated.lines() {
        if line.is_empty() {
            cli.print("");
        } else {
            cli.print(&format!("  {line}"));
        }
    }
}

fn diff(cli: &mut dyn Client, result: &Value) {
    let stat = text(result, "stat");
    let patch = text(result, "diff");
    if stat.is_empty() && patch.is_empty() {
        return note(cli, "no_changes_since", json!({}));
    }
    if !stat.is_empty() {
        cli.print(&format!("\n{stat}"));
    }
    if !patch.is_empty() {
        let mut lines = patch.lines();
        let first: Vec<_> = lines.by_ref().take(80).collect();
        let rest = lines.count();
        if rest == 0 {
            cli.print(&format!("\n{patch}"));
        } else {
            cli.print(&first.join("\n"));
            cli.print("");
            note(cli, "more_lines", json!({"count":rest}));
        }
    }
}

fn kept(cli: &mut dyn Client, result: &Value) {
    for (field, key) in [
        ("skipped_user_edits", "kept_user_edits"),
        ("skipped_oversize", "kept_oversize"),
        ("failed_deletes", "failed_deletes"),
    ] {
        let Some(paths) = result[field].as_array().filter(|v| !v.is_empty()) else {
            continue;
        };
        let mut files = paths
            .iter()
            .take(5)
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if paths.len() > 5 {
            files.push_str(&cli.translate(
                "cli.commands.shared.more_suffix",
                json!({"count":paths.len()-5}),
            ));
        }
        note(cli, key, json!({"files":files}));
    }
}

pub fn visible_history(snapshot: &Value) -> Vec<Value> {
    snapshot["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            if row["archived"] == true || row["archived"] == 1 {
                return None;
            }
            let mut fields = row.as_object()?.clone();
            fields.remove("row_id");
            Some(Value::Object(fields))
        })
        .collect()
}

fn execute(
    cli: &mut dyn Client,
    connection: &mut dyn Connection,
    command: &str,
) -> Result<(), GatewayClientError> {
    let mut all = false;
    let args: Vec<_> = command
        .split_whitespace()
        .skip(1)
        .filter(|arg| {
            let flag = arg.eq_ignore_ascii_case("--force") || arg.eq_ignore_ascii_case("--all");
            all |= flag;
            !flag
        })
        .collect();
    let id = cli.session_id().to_owned();
    let mut params = json!({"session_id":id});
    let Some(&hash) = args.first() else {
        let result = connection.call("rollback.list", params)?;
        if result["enabled"] == true {
            let list = listing(&result, cli.terminal_cwd());
            cli.print(&list);
        } else {
            note(cli, "not_enabled", json!({}));
        }
        return Ok(());
    };
    if hash.eq_ignore_ascii_case("diff") {
        if let Some(hash) = args.get(1) {
            params["hash"] = json!(hash);
            diff(cli, &connection.call("rollback.diff", params)?);
        } else {
            note(cli, "usage_diff", json!({}));
        }
        return Ok(());
    }
    params["hash"] = json!(hash);
    if let Some(file) = args.get(1) {
        params["file_path"] = json!(file);
    } else if all {
        params["all"] = json!(true);
    }
    let result = connection.call("rollback.restore", params)?;
    if result["success"] != true {
        cli.print(&format!("  ❌ {}", text(&result, "error")));
        return Ok(());
    }
    let mut fields = json!({"hash":text(&result,"restored_to"),"reason":text(&result,"reason")});
    if let Some(file) = args.get(1) {
        fields["file"] = json!(file);
        note(cli, "restored_file", fields);
    } else {
        note(cli, "restored_all", fields);
    }
    kept(cli, &result);
    note(cli, "snapshot_saved", json!({}));
    if result["history_removed"] == true
        || result["history_removed"].as_u64().is_some_and(|n| n > 0)
    {
        let snapshot = connection.call("session.resume", json!({"session_id":id}))?;
        cli.adopt_snapshot(&snapshot, visible_history(&snapshot));
        note(cli, "chat_turn_undone", json!({}));
    }
    Ok(())
}

pub fn rollback(cli: &mut dyn Client, connection: &mut dyn Connection, command: &str) {
    if let Err(error) = execute(cli, connection, command) {
        cli.print(&format!("  ❌ {}", error.message));
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TERMINAL_CWD", InputType::Text, None)]
};

crate::native::inputs::fields! {
    Params {
        file_path,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        checkpoints || [],
        diff => "",
        error,
        history_removed,
        reason => "",
        restored_to => "",
        stat => "",
        success,
    }
    Snapshot {
        messages,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Listed {
        enabled,
    }
}

crate::native::inputs::assign! {
    Params {
        set_all ["all"] => true,
        set_file_path ["file_path"],
    }
}

crate::native::inputs::checks! {
    Listed {
        has_enabled ["enabled"] truthy,
    }
    Result {
        has_history_removed ["history_removed"] truthy,
        has_success ["success"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        lines: Vec<String>,
        history: Vec<Value>,
        calls: Vec<Value>,
    }

    impl Client for Fake {
        fn session_id(&self) -> &str {
            "s"
        }
        fn terminal_cwd(&self) -> &str {
            "/tmp"
        }
        fn translate(&self, key: &str, fields: Value) -> String {
            format!("{key} {fields}")
        }
        fn print(&mut self, line: &str) {
            self.lines.push(line.to_owned());
        }
        fn adopt_snapshot(&mut self, _: &Value, history: Vec<Value>) {
            self.history = history;
        }
    }

    impl Connection for Fake {
        fn call(&mut self, method: &str, args: Value) -> Result<Value, GatewayClientError> {
            self.calls.push(args.clone());
            match method {
                "rollback.restore" => Ok(json!({"success":true,"history_removed":args["all"]})),
                "session.resume" => Ok(json!({"messages":[
                    {"archived":true},{"row_id":7,"role":"user"}
                ]})),
                _ => panic!("unexpected call"),
            }
        }
    }

    #[test]
    fn file_restore_never_forces_whole_tree() {
        let mut cli = Fake::default();
        let mut conn = Fake::default();
        rollback(&mut cli, &mut conn, "/rollback --force 1 path");
        assert_eq!(conn.calls.len(), 1);
        assert!(conn.calls[0].get("all").is_none());
        assert_eq!(conn.calls[0]["file_path"], "path");
        rollback(&mut cli, &mut conn, "/rollback 2 --ALL");
        assert_eq!(conn.calls.len(), 3);
        assert_eq!(conn.calls[1]["all"], true);
        assert_eq!(cli.history, vec![json!({"role":"user"})]);
    }

    #[test]
    fn truncate_diff_and_format_list() {
        let mut cli = Fake::default();
        diff(&mut cli, &json!({"diff":"x\n".repeat(81)}));
        assert_eq!(cli.lines[0].lines().count(), 80);
        assert!(cli.lines.last().unwrap().contains("more_lines"));
        let data = json!({"checkpoints":[{"hash":"012345678","timestamp":"2025-03-01T01:02:03Z"}]});
        assert!(listing(&data, "/tmp").contains("0123456  2025-03-01 01:02"));
    }
}
