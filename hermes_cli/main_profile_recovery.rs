//! Recovery paths that remain safe when active_profile points to a removed profile.

fn command_argv<'a>(mut args: &'a [&'a str]) -> &'a [&'a str] {
    while let Some((&head, rest)) = args.split_first() {
        if head == "--" {
            return rest;
        }
        if !head.starts_with('-') {
            break;
        }
        args = match head {
            "-z" | "--oneshot" | "-m" | "--model" | "--provider" | "--reasoning" | "-t"
            | "--toolsets" | "-r" | "--resume" | "-s" | "--skills" | "--usage-file" | "--in"
            | "--cpu-profile" | "-c" | "--continue" | "-p" | "--profile" => {
                rest.get(1..).unwrap_or_default()
            }
            _ => rest,
        };
    }
    args
}

fn uninstall_keeps_data(mut args: &[&str]) -> bool {
    const FLAGS: &[&str] = &[
        "--help",
        "--full",
        "--gui",
        "--data",
        "--migrate-from-source",
        "--keep-checkout",
        "--force-stop",
        "--json",
        "--inspect-source-migration",
        "--running-app-path",
        "--bundle-version",
        "--bundle-commit",
        "--bundle-commit-date",
        "--no-reregister-service",
        "--gui-summary",
        "--yes",
        "--dry-run",
        "--desktop-userdata",
    ];
    let mut mode = None;
    let mut destructive = false;
    while let Some((&token, rest)) = args.split_first() {
        args = rest;
        match token {
            "--" => break,
            "-h" => return true,
            "-y" => continue,
            _ if !token.starts_with("--") => continue,
            _ => (),
        }
        let (prefix, inline) = token
            .split_once('=')
            .map_or((token, None), |(k, v)| (k, Some(v)));
        let mut options = FLAGS
            .iter()
            .copied()
            .filter(|flag| flag.starts_with(prefix));
        let flag = if FLAGS.contains(&prefix) {
            prefix
        } else {
            match (options.next(), options.next()) {
                (Some(unique), None) => unique,
                (None, _) => continue,
                _ => return false,
            }
        };
        match flag {
            "--migrate-from-source"
            | "--running-app-path"
            | "--bundle-version"
            | "--bundle-commit"
            | "--bundle-commit-date"
            | "--desktop-userdata" => {
                let value = if let Some(value) = inline {
                    value
                } else if let Some((&value, rest)) = args.split_first() {
                    if value.starts_with('-') && value.parse::<i64>().is_err() {
                        return false;
                    }
                    args = rest;
                    value
                } else {
                    return false;
                };
                if flag == "--bundle-commit-date" && value.parse::<i64>().is_err() {
                    return false;
                }
            }
            _ if inline.is_some() => return false,
            "--help" => return true,
            _ => (),
        }
        if matches!(
            flag,
            "--full" | "--data" | "--gui" | "--migrate-from-source"
        ) {
            if mode.replace(flag).is_some_and(|old| old != flag) {
                return false;
            }
            destructive |= matches!(flag, "--full" | "--data");
        }
    }
    !destructive
}

pub fn is_stale_profile_recovery_command(argv: &[&str]) -> bool {
    match command_argv(argv) {
        ["profile", "list", ..] => true,
        ["profile", "use", name, ..] => name.eq_ignore_ascii_case("default"),
        ["uninstall", args @ ..] => uninstall_keeps_data(args),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_stale_profile_recovery_command as allowed;

    #[test]
    fn only_recovery_commands_can_fall_back_to_default() {
        assert!(allowed(&["--reasoning", "high", "profile", "list"]));
        assert!(allowed(&["--", "profile", "use", "Default"]));
        assert!(!allowed(&["-m", "profile", "list"]));
        assert!(!allowed(&["profile", "use", "other"]));
        assert!(!allowed(&["chat"]));
    }

    #[test]
    fn rejects_data_loss_ambiguous_options_and_missing_values() {
        for flag in [
            "--full",
            "--fu",
            "--dat",
            "--d",
            "--f",
            "--data=yes",
            "--migrate",
        ] {
            assert!(!allowed(&["uninstall", "-y", flag]));
        }
        assert!(allowed(&["uninstall", "--gui"]));
        assert!(allowed(&[
            "uninstall",
            "--migrate-from-source=src",
            "--keep-checkout"
        ]));
        assert!(allowed(&["uninstall", "--full", "--help"]));
        assert!(allowed(&["uninstall"]));
    }
}
