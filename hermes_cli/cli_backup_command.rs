//! Dispatch a backup subcommand without interpreting its file arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backup {
    Snapshot,
    Export,
    Import,
}

pub fn backup_command(cmd: &str) -> Option<(Backup, String)> {
    let (_, rest) = cmd.trim_start().split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let (name, args) = rest
        .split_once(char::is_whitespace)
        .map_or((rest, ""), |(name, args)| (name, args.trim_start()));
    let sub = name.to_lowercase();
    let operation = match sub.as_str() {
        "snapshot" => Backup::Snapshot,
        "export" => Backup::Export,
        "import" => Backup::Import,
        _ => return None,
    };
    let mut line = format!("/{sub}");
    if !args.is_empty() {
        line.push(' ');
        line.push_str(args);
    }
    Some((operation, line))
}

/// The supplied handler owns authorization and any archive or snapshot I/O.
pub fn run_backup_command(
    cmd: &str,
    usage: &str,
    dispatch: impl FnOnce(Backup, &str) -> Result<String, String>,
) -> Result<String, String> {
    match backup_command(cmd) {
        Some((op, line)) => dispatch(op, &line),
        None => Ok(usage
            .replace("\r\n", "\n")
            .split_terminator([
                '\r', '\n', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}',
                '\u{2029}',
            ])
            .map(|s| format!("  {s}"))
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

pub fn lookup_subcommands(key: &str) -> Option<&'static str> {
    match key {
        "snapshot" => Some("_handle_snapshot_command"),
        "export" => Some("_handle_export_command"),
        "import" => Some("_handle_import_command"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_arguments_after_subcommand() {
        assert_eq!(
            backup_command("  /backup   ExPoRt  'a  b'   -o x  "),
            Some((Backup::Export, "/export 'a  b'   -o x  ".into()))
        );
        assert_eq!(
            backup_command("/backup snapshot  "),
            Some((Backup::Snapshot, "/snapshot".into()))
        );
        assert_eq!(
            backup_command("/backup import\nfile"),
            Some((Backup::Import, "/import file".into()))
        );
        for cmd in ["/backup", "/backup other"] {
            let result = run_backup_command(cmd, "one\ntwo", |_, _| panic!());
            assert_eq!(result.unwrap(), "  one\n  two");
        }
    }
}

#[test]
fn usage_handles_localized_line_boundaries() {
    assert_eq!(
        run_backup_command("/backup", "一覧\r出力\u{2028}入力\r\n", |_, _| panic!()).unwrap(),
        "  一覧\n  出力\n  入力"
    );
    assert_eq!(
        run_backup_command("/backup IMPORT  a b", "", |operation, cmd| {
            assert_eq!(operation, Backup::Import);
            Ok(cmd.into())
        })
        .unwrap(),
        "/import a b"
    );
}
